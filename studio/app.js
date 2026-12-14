const $ = selector => document.querySelector(selector)
const icon = name => `<svg aria-hidden="true" class="i"><use href="/icons.svg#${name}"/></svg>`
const button = (action, glyph, title, classes = '') =>
  `<button type="button" class="icon ${classes}" data-action="${action}" aria-label="${title}" title="${title}">${icon(glyph)}</button>`
const escape = value => String(value).replaceAll('&', '&amp;').replaceAll('<', '&lt;')
  .replaceAll('>', '&gt;').replaceAll('"', '&quot;')
const separator = '<div class="sep"></div>'
const mark = '<svg class="mark" aria-hidden="true" viewBox="0 0 32 32" fill="currentColor"><path d="M2 28V15L15 2h13L2 28Z M12 28l16-16v9l-7 7Z"/></svg>'
const colors = ['#FA5737', '#F6B942', '#FFF5D7', '#52B6AD', '#426C9E', '#1C344A', '#AB86CA']
const glyphs = {rectangle: 'square', ellipse: 'circle', path: 'spline', raster: 'image', sun: 'sun', clouds: 'cloud',
  peaks: 'mountain', alpine: 'mountain-snow', birds: 'bird', lake: 'waves', pines: 'trees',
  boat: 'sailboat', shore: 'tree-pine'}
const glyph = layer => layer.typography ? 'art-text' : project?.demo && Object.hasOwn(glyphs, layer.id)
  ? glyphs[layer.id] : Object.hasOwn(glyphs, layer.kind) ? glyphs[layer.kind] : 'spline'
const names = {sky: 'Morning sky', clouds: 'Cirrus clouds', peaks: 'Distant peaks', alpine: 'Summit',
  birds: 'Swifts', hills: 'Foothills', light: 'Reflections', pines: 'Pine forest',
  boat: 'Sailboat', shore: 'Near shore'}
function title(layer) {
  if (layer.name) return layer.name
  if (layer.typography) {
    const excerpt = Array.from(layer.typography.text.trim().replace(/\s+/g, ' '))
    if (excerpt.length) return excerpt.slice(0, 36).join('') + (excerpt.length > 36 ? '…' : '')
  }
  return project?.demo && Object.hasOwn(names, layer.id)
    ? names[layer.id] : layer.id.replace(/(^|[_.-]+)(\w)/g, (_, space, char) => (space ? ' ' : '') + char.toUpperCase())
}
const projectPrefix = location.pathname.match(/^\/projects\/[0-9a-f]{32}\/?$/)?.[0].replace(/\/$/, '') || ''
let project, importing = false
let doc, busy = false, drag, preview, pen, toastTimer, polling = false
let stateTag = null, stateReadEpoch = 0
let tool = 'select', grid = true, bounds = true, zoom = 1, pan = [0, 0], tab = 'design'
let mode = 'draw', boardId = '', drawTool = 'select'
const boardDrafts = new Map()
const maxArtboardSide = 4_294_967_295
const artboardNumber = new Intl.NumberFormat(undefined, {useGrouping: false, maximumFractionDigits: 4})
const artboardSizeText = (width, height) => `${artboardNumber.format(width)} × ${artboardNumber.format(height)}`
const validArtboardSide = value => Number.isFinite(value) && value >= 1 && value <= maxArtboardSide
const artboards = () => doc.artboards || [{
  id: 'main', name: 'Artboard 1', x: 0, y: 0, width: doc.width, height: doc.height, locked: false,
}]
const activeBoard = () => artboards().find(board => board.id === boardId) || artboards()[0]
const workspaceNames = {canvas: 'Canvas', draw: 'Draw', photo: 'Photo', video: 'Video', audio: 'Audio', docs: 'Docs', sculpt: 'Sculpt'}
const workspaceTitle = () => workspaceNames[mode]
let videoFrame = 0, playback = null, videoSettingsDraft = null, videoAnchorPoint
let videoMuted = false, videoSoundStatus = '', videoWavDownload = null
const videoWavTouched = {from: false, to: false}
let videoChannels = new Map(), videoShapeSegments = new Map()
const videoLayer = () => focusedGroup ? null : layers.get(doc.selection)
const rasterNodes = new Map()
const pngAssetPath = id => typeof id === 'string' && /^[0-9a-f]{64}$/.test(id)
  ? `${projectPrefix}/assets/${id}.png` : ''

function fragment() {
  const params = new URLSearchParams(location.hash.slice(1))
  const workspace = params.get('workspace')
  return {mode: Object.hasOwn(workspaceNames, workspace) ? workspace : 'draw', id: params.get('board') || ''}
}

function boardHash(targetMode = mode, id) {
  const params = new URLSearchParams({workspace: targetMode})
  if (id) params.set('board', id)
  if (targetMode === 'audio' && audioView === 'beats') params.set('view', 'beats')
  if (targetMode === 'docs' && docsView === 'sheets') {
    params.set('view', 'sheets')
    if (sheetId) params.set('sheet', sheetId)
    params.set('cell', sheetAddress(sheetActive))
  }
  if (targetMode==='docs' && docsView==='slides') {
    params.set('view','slides')
    if (slideId) params.set('slide',slideId)
  }
  return '#' + params
}

function openProject(url) {
  return mode !== 'draw' ? url + boardHash() : url
}

function updateRoute(method = 'replaceState') {
  if (mode === 'draw' && !doc.artboards && !location.hash) return
  const hash = boardHash(mode, activeBoard().id)
  if (location.hash !== hash) history[method](null, '', hash)
}

function changeView(nextMode, nextId, method) {
  if (mode === 'canvas' && (nextMode !== 'canvas' || nextId !== activeBoard().id)) {
    prototypeDownload?.controller.abort()
    prototypeDownload = null
    prototypeDownloadMessage = null
  }
  if (mode==='canvas' && nextMode!=='canvas') {
    colorExportRequest?.abort()
    colorExportRequest=undefined
    colorExportStatus=''
  }
  cancelCanvasFrameResize()
  clearOnionPreview()
  const onionPopover = $('#onion-options')
  if (onionPopover.matches(':popover-open')) onionPopover.hidePopover()
  if (drag?.brush) endPhotoStroke(false)
  photoBrushCursor = null
  resetRetouchSources()
  if ($('#brush-options').matches(':popover-open')) $('#brush-options').hidePopover()
  stopVideo(false)
  imageExportController?.abort()
  if ($('#png-export').matches(':popover-open')) $('#png-export').hidePopover()
  if (mode === 'video') {
    endVideoSpanGesture()
    stopVideoLanesRead()
    videoWavDownload?.abort()
    const exportDialog = $('#video-wav-export')
    if (exportDialog.matches(':popover-open')) exportDialog.hidePopover()
  }
  if (mode === 'audio') {
    stopAudio(false)
    audioMix = null
    audioDownload?.abort()
    if ($('#audio-bounce-export').matches(':popover-open')) $('#audio-bounce-export').hidePopover()
  }
  if (mode === 'docs') {
    docsDownload?.abort()
    closeSheetExport()
  }
  if (mode === 'photo' && nextMode !== 'photo') {
    oraDownload?.abort()
    const menu = $('#photo-export-menu')
    if (menu.matches(':popover-open')) menu.hidePopover()
  }
  if (mode === 'sculpt') leaveSculpt()
  const nextBoard = artboards().find(board => board.id === nextId) || artboards()[0]
  if (drag) {
    const stage = $('#stage'), pointer = drag.pointer
    drag = preview = null
    delete stage.dataset.transforming
    stage.classList.remove('dragging')
    if (stage.hasPointerCapture(pointer)) stage.releasePointerCapture(pointer)
  }
  if (nextMode !== mode) {
    if (mode === 'canvas' || nextMode === 'canvas') tab = 'design'
    if (nextMode === 'video') focusedGroup = null
    if (mode === 'draw') drawTool = tool
    mode = nextMode
    tool = mode === 'canvas' ? 'hand' : mode === 'photo' || mode === 'video' ? 'select' : drawTool
    grouping = false
    groupPicks.clear()
  }
  boardId = nextBoard.id
  pen = null
  zoom = 1
  pan = [0, 0]
  updateRoute(method)
  syncWorkspace()
  panels()
  draw()
}

const restoreView = () => {
  if (!doc) return
  const next = fragment()
  if (next.mode === 'docs') restoreSheetRoute()
  if (next.mode === 'audio') restoreAudioView()
  if (mode !== next.mode || activeBoard().id !== (next.id || artboards()[0].id)) {
    changeView(next.mode, next.id)
  } else if (mode === 'audio') panels()
  else if (mode === 'docs') {
    syncSheetsWorkspace()
    panels()
    if (docsView === 'sheets') revealSheetCell()
  }
}
window.addEventListener('hashchange', restoreView)

const selected = () => doc.layers.find(layer => layer.id === (drag?.id || doc.selection))
let groups, layers, parents, roots, worldMatrices, lockedNodes
let focusedGroup, grouping = false, groupPicks = new Set(), booleanError = ''
const booleanModes = [
  ['union', 'Union', 'Keep the area covered by either shape'],
  ['intersect', 'Intersect', 'Keep only the overlap'],
  ['exclude', 'Exclude', 'Keep the parts outside the overlap'],
  ['subtract', 'Subtract front', 'Remove the front shape from the back shape'],
  ['reverse-subtract', 'Subtract back', 'Remove the back shape from the front shape'],
]
const collapsed = new Set()
const displayedLayer = () => focusedGroup ? null : selected()
const nodeTitle = node => node.name || (groups.has(node.id) ? node.id.replace(/^group-(\d+)$/, 'Group $1') : title(node))
const matrixValues = matrix => [matrix.a, matrix.b, matrix.c, matrix.d, matrix.e, matrix.f]
const svgMatrix = matrix => `matrix(${matrix.join(' ')})`
let selectionFrame
const handleLabels = {nw: 'Resize top left', ne: 'Resize top right',
  sw: 'Resize bottom left', se: 'Resize bottom right', rotate: 'Rotate selection'}
const transformHandles = Object.entries(handleLabels).map(([key, label]) => {
  const hint = key === 'rotate' ? 'Shift snaps to 15°' : 'Shift keeps aspect ratio · Alt resizes from center'
  return `<button type="button" class="transform-handle ${key}" data-handle="${key}" tabindex="-1"
    aria-label="${label}" aria-description="${hint}" title="${label} · ${hint}"></button>`
}).join('')

function activeWorldMatrix(id) {
  const world = worldMatrices.get(id), delta = drag?.handle?.worldDelta
  if (!delta) return world
  for (let child = id; child; child = parents.get(child)) {
    if (child === drag.id) return delta.multiply(world)
  }
  return world
}

function indexScene() {
  groups = new Map((doc.groups || []).map(group => [group.id, group]))
  layers = new Map(doc.layers.map(layer => [layer.id, layer]))
  parents = new Map()
  for (const group of groups.values()) {
    for (const id of group.members) parents.set(id, group.id)
  }
  const order = new Map(doc.layers.map((layer, index) => [layer.id, index]))
  const childOrder = id => {
    if (!order.has(id)) order.set(id, Math.min(...groups.get(id).members.map(childOrder)))
    return order.get(id)
  }
  roots = [...layers.keys(), ...groups.keys()]
    .filter(id => !parents.has(id)).sort((a, b) => childOrder(a) - childOrder(b))

  worldMatrices = new Map()
  lockedNodes = new Set()
  function visit(id, parentMatrix) {
    const group = groups.get(id), node = group || layers.get(id)
    const world = parentMatrix.multiply(new DOMMatrix(node.transform || undefined))
    worldMatrices.set(id, world)
    let locked = Boolean(node.locked)
    if (group) {
      for (const child of group.members) {
        visit(child, world)
        if (lockedNodes.has(child)) locked = true
      }
    }
    if (locked) lockedNodes.add(id)
  }
  for (const id of roots) visit(id, new DOMMatrix())
  if (!groups.has(focusedGroup)) focusedGroup = null
  for (const id of collapsed) if (!groups.has(id)) collapsed.delete(id)
  for (const id of groupPicks) if (!layers.has(id) && !groups.has(id)) groupPicks.delete(id)
  for (const id of rasterNodes.keys()) if (layers.get(id)?.kind !== 'raster') rasterNodes.delete(id)
  videoChannels = new Map(doc.layers.filter(layer => layer.keyframes?.length).map(layer => [
    layer.id, videoProperties.map(key => layer.keyframes.filter(item => item[key] !== undefined)
      .map(item => [item.frame, item[key], item.easing?.[key]])),
  ]))
  videoShapeSegments = new Map(doc.layers.filter(layer => layer.shape_segments?.length).map(layer => [
    layer.id, new Map(layer.shape_segments.map(segment => [segment.from, segment])),
  ]))
}

function groupingProblem() {
  const picks = [...groupPicks]
  if (picks.length < 2) return 'Select two or more layers or groups.'
  if (picks.some(id => parents.get(id) !== parents.get(picks[0]))) return 'Select items from the same group, or items at the top level.'
  if (picks.some(id => lockedNodes.has(id))) return 'Unlock the selected items and their children.'
  if (picks.some(id => groups.get(parents.get(id))?.clip === id)) return 'Clear clipping before grouping the mask.'
  return ''
}

function say(message) {
  const toast = $('#toast')
  clearTimeout(toastTimer)
  toast.textContent = message
  toast.hidden = false
  toastTimer = setTimeout(() => { toast.hidden = true }, 4800)
}

function toolbar() {
  if (mode === 'docs' || mode === 'sculpt') return ''
  if (mode === 'photo' || mode === 'video') {
    return button('tool:select', 'mouse-pointer-2', mode === 'video' ? 'Select layer (V)' : 'Select and move (V)', tool === 'select' ? 'active' : '')
      + (mode === 'photo'
        ? button('tool:brush', 'photo-brush', 'Brush (P)', tool === 'brush' ? 'active' : '')
          + button('tool:eraser', 'photo-eraser', 'Eraser (E)', tool === 'eraser' ? 'active' : '')
          + button('tool:clone', 'photo-clone', 'Clone stamp (S)', tool === 'clone' ? 'active' : '')
          + button('tool:heal', 'photo-heal', 'Heal (J)', tool === 'heal' ? 'active' : '')
          + button('tool:repair', 'photo-spot', 'Spot repair (Shift+J)', tool === 'repair' ? 'active' : '')
          + `<button type="button" id="brush-settings" class="icon" popovertarget="brush-options"
            aria-haspopup="dialog" aria-label="Brush settings" title="Brush settings">${icon('palette')}</button>`
        : '')
      + button('tool:hand', 'hand', 'Pan (H)', tool === 'hand' ? 'active' : '')
      + button('tool:zoom', 'zoom-in', 'Zoom (Z)', tool === 'zoom' ? 'active' : '')
      + separator + button('bounds', 'scan', 'Toggle selection bounds (B)', bounds ? 'active' : '')
      + button('fit', 'maximize', 'Fit artboard (0)')
  }
  if (mode === 'canvas') {
    return button('tool:hand', 'hand', 'Pan (H)', tool === 'hand' ? 'active' : '')
      + button('tool:zoom', 'zoom-in', 'Zoom (Z)', tool === 'zoom' ? 'active' : '')
      + button('tool:text', 'art-text', 'Text (T)', tool === 'text' ? 'active' : '')
      + separator + button('grid', 'grid-2x2', 'Toggle grid (G)', grid ? 'active' : '')
      + button('fit', 'maximize', 'Fit artboard (0)')
  }
  return ['select', 'direct', 'pen', 'hand', 'rectangle', 'ellipse', 'text', 'zoom'].map((name, index) => button(
    'tool:' + name, ['mouse-pointer-2', 'spline', 'pen-tool', 'hand', 'square', 'circle', 'art-text', 'zoom-in'][index],
    ['Select and move (V)', 'Direct select (A)', 'Draw path (P)', 'Pan (H)', 'Draw rectangle (R)', 'Draw ellipse (E)', 'Text (T)', 'Zoom (Z)'][index],
    tool === name ? 'active' : '',
  )).join('') + separator + button('bounds', 'scan', 'Toggle selection bounds (B)', bounds ? 'active' : '')
    + button('grid', 'grid-2x2', 'Toggle grid (G)', grid ? 'active' : '') + button('fit', 'maximize', 'Fit artboard (0)')
}

function progressLink() {
  if (!project.progress_url) return ''
  try {
    const url = new URL(project.progress_url)
    if (!['http:', 'https:'].includes(url.protocol)) return ''
    return `<a class="progress" aria-label="Progress" href="${escape(url.href)}" target="_blank" rel="noopener"><span>Progress</span>${icon('arrow-up-right')}</a>`
  } catch {
    return ''
  }
}

function mount() {
  $('#studio').innerHTML = `<section id="editor"><header class="bar">
    <button type="button" class="brand" popovertarget="workspaces" aria-label="Liris Draw workspaces">
      ${mark}<span><span class="brand-suite">Liris </span><span id="workspace-name">Draw</span></span>${icon('chevron-down')}
    </button>
    <section id="workspaces" popover aria-labelledby="workspaces-heading" tabindex="-1" autofocus>
      <h2 id="workspaces-heading">Liris workspaces</h2>
      <ul>
        <li data-workspace="canvas"><button type="button" data-action="workspace:canvas"><strong>Canvas</strong><span class="workspace-status"></span></button><p>Graphic and UI design, layout, typography</p></li>
        <li data-workspace="draw"><button type="button" data-action="workspace:draw"><strong>Draw</strong><span class="workspace-status"></span></button><p>Illustration and 2D animation</p></li>
        <li data-workspace="photo"><button type="button" data-action="workspace:photo"><strong>Photo</strong><span class="workspace-status"></span></button><p>PNG images and layered compositions</p></li>
        <li data-workspace="video"><button type="button" data-action="workspace:video"><strong>Video</strong><span class="workspace-status"></span></button><p>Animate layer position and opacity</p></li>
        <li data-workspace="audio"><button type="button" data-action="workspace:audio"><strong>Audio</strong><span class="workspace-status"></span></button><p>Make beats, arrange audio clips, and mix</p></li>
        <li data-workspace="sculpt"><button type="button" data-action="workspace:sculpt"><strong>Sculpt</strong><span class="workspace-status"></span></button><p>Inspect, transform and export 3D meshes</p></li>
        <li data-workspace="docs"><button type="button" data-action="workspace:docs"><strong>Docs</strong><span class="workspace-status"></span></button><p>Write documents, edit sheets and present slides</p></li>
      </ul>
    </section>
    <span class="breadcrumb muted">${icon('chevron-right')}</span>
    <button type="button" class="project-name" popovertarget="project-menu" aria-label="Projects · ${escape(project.name)}">
      <span>${escape(project.name)}</span>${icon('chevron-down')}
    </button>
    <section id="project-menu" popover aria-labelledby="project-heading">
      <h2 id="project-heading">Projects</h2>
      <div id="project-list" role="group" aria-label="Local projects"></div>
      <div class="project-actions">
        <button type="button" id="open-new-project">${icon('plus')}New project…</button>
        <button type="button" id="import-svg">${icon('folder-open')}Import SVG…</button>
        <button type="button" data-action="open-png" title="JPEG, PNG or OpenRaster">${icon('image')}Open image as project…</button>
        <button type="button" data-action="place-png" title="JPEG or PNG">${icon('plus')}Place image…</button>
        <button type="button" id="project-open-mov" data-action="video-open-mov" title="${movImportScope}" aria-description="${movImportScope}">${icon('folder-open')}Open MOV as project…</button>
        <button type="button" id="project-open-timeline" data-action="video-open-timeline">${icon('folder-open')}Open timeline ZIP as project…</button>
        <button type="button" data-action="audio-open-midi">${icon('folder-open')}Open MIDI as project…</button>
        <button type="button" data-action="audio-add-midi">${icon('plus')}Add MIDI to Beats…</button>
        <button type="button" data-action="audio-open">${icon('waves')}Open WAV or AIFF as project…</button>
        <button type="button" data-action="audio-place">${icon('plus')}Place WAV or AIFF…</button>
        <button type="button" data-action="docs-open">${icon('folder-open')}Open TXT or DOCX as project…</button>
        <button type="button" id="project-open-pptx" data-action="slides-open-pptx">${icon('monitor')}Open PowerPoint as project…</button>
        <button type="button" data-action="sheet-open-delimited">${icon('grid-2x2')}Open CSV, TSV or XLSX as project…</button>
        <small class="muted docs-file-scope">${docxScope}</small>
        <button type="button" data-action="sculpt-open">${icon('boxes')}Open OBJ or GLB as project…</button>
        <button type="button" data-action="sculpt-place">${icon('plus')}Place OBJ or GLB…</button>
        <a data-board-export href="${projectPrefix}/export.svg" download="${escape(project.filename)}">${icon('download')}Download SVG</a>
      </div>
    </section>
    <input id="svg-file" type="file" accept=".svg,image/svg+xml" hidden>
    <input id="open-png-file" type="file" accept=".jpg,.jpeg,.png,.ora,image/jpeg,image/png,${ORA_MEDIA}" hidden>
    <input id="place-png-file" type="file" accept=".jpg,.jpeg,.png,image/jpeg,image/png" hidden>
    <input id="open-mov-file" type="file" accept=".mov,video/quicktime" hidden>
    <input id="open-wav-file" type="file" accept=".wav,.aif,.aiff,.aifc,audio/wav,audio/x-wav,audio/aiff,audio/x-aiff" hidden>
    <input id="place-wav-file" type="file" accept=".wav,.aif,.aiff,.aifc,audio/wav,audio/x-wav,audio/aiff,audio/x-aiff" hidden>
    <input id="sculpt-texture-file" type="file" accept=".png,image/png" hidden>
    <input id="open-obj-file" type="file" accept=".obj,.glb,model/obj,model/gltf-binary" hidden>
    <input id="place-obj-file" type="file" accept=".obj,.glb,model/obj,model/gltf-binary" hidden>
    <input id="open-pptx-file" type="file" accept=".pptx,${slidesPptxType}" hidden>
    <input id="open-doc-file" type="file" accept=".txt,.docx,text/plain,${docxMime}" hidden>
    <input id="open-delimited-file" type="file" accept=".csv,.tsv,.xlsx,text/csv,text/tab-separated-values,application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" hidden>
    <div class="spacer"></div>
    <div class="chip"><i></i><span id="connection">Saved locally</span></div>${separator}
    <div class="ctrl">${button('undo', 'undo-2', 'Undo (Ctrl Z)')}${button('redo', 'redo-2', 'Redo (Ctrl Shift Z)')}</div>
    ${button('panel', 'panel-right', 'Toggle inspector', 'mobile')}
    ${button('guide', 'terminal', 'CLI setup')}
    ${progressLink()}
    <div class="export-actions">
      <div id="sculpt-exports" hidden>
        <button type="button" class="cta" id="sculpt-model-settings" popovertarget="sculpt-model-export" aria-haspopup="dialog" aria-label="Export 3D model">${icon('download')}<span>Model</span></button>
        <button type="button" class="cta" id="sculpt-png-settings" popovertarget="sculpt-png-export"
          aria-haspopup="dialog" aria-label="Export mesh PNG" title="Export mesh PNG"><span>PNG</span>${icon('chevron-down')}</button>
      </div>
      <section id="sculpt-model-export" popover role="dialog" aria-labelledby="sculpt-model-export-title">
        <h2 id="sculpt-model-export-title">Export 3D model</h2>
        <p class="muted">Exports saved geometry. Apply any transform edits you want to include.</p>
        <div class="sculpt-model-option">
          <button type="button" class="cta" id="sculpt-export-glb" data-action="sculpt-export:glb">${icon('download')}Download GLB</button>
          <p>Binary glTF with material names and embedded color textures, including painted tiles.</p>
        </div>
        <div class="sculpt-model-option">
          <button type="button" id="sculpt-export" data-action="sculpt-export">${icon('download')}Download OBJ</button>
          <p>Wavefront geometry without embedded textures.</p>
        </div>
        <p id="sculpt-model-status" role="status" hidden></p>
      </section>
      ${sculptPngPopover()}
      <button type="button" class="cta" id="docs-export" popovertarget="docs-export-menu" aria-label="Export document" hidden>${icon('download')}Export</button>
      <section id="docs-export-menu" popover aria-label="Export saved document">
        <button type="button" data-action="docs-download:txt">Download TXT</button>
        <button type="button" data-action="docs-download:md">Download Markdown</button>
        <button type="button" data-action="docs-download:docx">Download DOCX</button>
        <p class="muted docs-file-scope">DOCX keeps inline formatting. TXT and Markdown export the text without inline marks.</p>
        <p class="muted" id="docs-export-note">Downloads the saved revision.</p>
      </section>
      <button type="button" class="cta" id="sheet-export" popovertarget="sheet-export-menu" aria-label="Export spreadsheet"
        aria-haspopup="dialog" hidden>${icon('download')}Export</button>
      <section id="sheet-export-menu" popover role="dialog" aria-labelledby="sheet-export-heading">
        <h2 id="sheet-export-heading">Export spreadsheet</h2>
        <p id="sheet-export-name" class="muted"></p>
        <button type="button" data-action="sheet-export:csv">${icon('download')}Download CSV</button>
        <button type="button" data-action="sheet-export:tsv">${icon('download')}Download TSV</button>
        <button type="button" data-action="sheet-export:xlsx">${icon('download')}Download XLSX workbook</button>
        <p class="muted">XLSX preserves sheets, supported formulas, text emphasis, horizontal alignment, RGB text and fill colors, and basic number formats. Charts and macros are omitted.</p>
        <p id="sheet-export-note" class="muted">CSV and TSV export calculated values from the saved sheet.</p>
        <p id="sheet-export-status" role="status" hidden></p>
        <p id="sheet-export-error" role="alert" hidden></p>
      </section>
      <button type="button" class="cta" id="audio-bounce" popovertarget="audio-bounce-export" aria-haspopup="dialog" aria-label="Export audio" title="Export a mix, MIDI, or stems" hidden>${icon('download')}Export audio</button>
      <section id="audio-bounce-export" class="video-wav" popover role="dialog" aria-labelledby="audio-bounce-title">
        <h2 id="audio-bounce-title">Export audio</h2>
        <form id="audio-bounce-form">
          <label class="wav-depth" for="audio-bounce-format">Format<select id="audio-bounce-format">
            <option value="wav">WAV mix</option><option value="aiff">AIFF mix</option>
            <option value="midi">MIDI</option><option value="stems">Stems (ZIP)</option>
          </select></label>
          ${wavDepthField('audio-bounce-depth')}
          <fieldset id="audio-midi-fields" hidden>
            <label class="wav-depth">Source<select id="audio-midi-pattern"></select></label>
            <label class="wav-depth">Timing<select id="audio-midi-timing"><option value="played">Played (with swing)</option>
              <option value="written">Written (grid)</option></select></label>
            <label class="wav-depth">Tracks<select id="audio-midi-split"><option value="voice">One per voice (Type 1)</option>
              <option value="single">Single (Type 0)</option></select></label>
            <label class="wav-depth">Drum pitches<select id="audio-midi-drums"><option value="gm">General MIDI</option>
              <option value="authored">As written</option></select></label>
          </fieldset>
          <fieldset id="audio-stems-fields" hidden>
            <label class="wav-depth">Group by<select id="audio-stems-group"><option value="voice">Instrument voice</option>
              <option value="track">Playlist track</option></select></label>
            ${wavDepthField('audio-stems-depth','32f')}
            <div class="audio-stem-range">
              <label>Start sample<input id="audio-stems-start" type="number" min="0" max="${AUDIO_MAX_FRAME}" step="1" placeholder="0"></label>
              <label>End sample (exclusive)<input id="audio-stems-end" type="number" min="1" max="${AUDIO_MAX_FRAME}" step="1"></label>
            </div>
          </fieldset>
          <output id="audio-bounce-info"></output>
          <p id="audio-bounce-format-note" class="muted" hidden></p>
          <p id="audio-bounce-limit" class="png-warning" role="status" hidden></p>
          <p id="audio-bounce-error" class="png-warning" role="alert" hidden></p>
          <div class="png-actions">
            <button type="submit" id="audio-bounce-download" class="cta">${icon('download')}Download WAV</button>
            <button type="button" id="audio-bounce-review" hidden>Review latest</button>
            <button type="button" id="audio-bounce-cancel" hidden>Cancel export</button>
          </div>
        </form>
      </section>
      <a class="cta" aria-label="Export SVG" title="Download SVG" data-board-export href="${projectPrefix}/export.svg" download="${escape(project.filename)}">${icon('download')}Export SVG</a>
      <button class="cta png-settings" id="png-settings" popovertarget="png-export" type="button"
        aria-haspopup="dialog" aria-label="Image export settings" title="Export PNG or JPEG">${icon('chevron-down')}</button>
      <button class="cta" id="video-export" popovertarget="png-export" type="button"
        aria-haspopup="dialog" aria-label="Export video" title="Export a movie, animation, or still image" hidden>${icon('download')}Export video</button>
      <section id="photo-export-menu" role="dialog" popover aria-label="Photo export options">
        <button type="button" id="photo-export-png" data-action="photo-export-png" aria-haspopup="dialog">${icon('image')}Export PNG…</button>
        <button type="button" id="photo-export-jpeg" data-action="photo-export-jpeg" aria-haspopup="dialog">${icon('image')}Export JPEG…</button>
        <button type="button" id="photo-export-ora" data-action="photo-export-ora">${icon('layers')}Download ORA</button>
        <p id="photo-mask-export-note" class="muted" hidden>SVG and the project retain hidden pixels. ORA export requires applying or removing editable masks.</p>
        <a id="photo-export-svg" data-action="photo-export-svg" data-board-export href="${projectPrefix}/export.svg" download="${escape(project.filename)}">${icon('download')}Download SVG</a>
        <p class="muted">ORA exports the saved raster layers.</p>
        <p id="photo-ora-status" class="muted" role="status" hidden></p>
        <p id="photo-ora-error" role="alert" hidden></p>
      </section>
    </div>
    <section id="png-export" role="dialog" popover aria-labelledby="png-heading">
      <h2 id="png-heading">Export image</h2>
      <p id="png-artboard" class="muted"></p>
      <form id="png-form">
        <div class="png-field" id="png-format-field" hidden>
          <label for="png-format">Output</label>
          <select id="png-format" autofocus><option value="still">PNG</option><option value="jpeg">JPEG</option><option value="apng">Animated PNG</option><option value="gif">Animated GIF</option><option value="sprite-sheet">Sprite sheet (ZIP)</option><option value="lottie">Lottie JSON</option><option value="mov">QuickTime (MOV)</option><option value="otio">OpenTimelineIO (ZIP)</option><option value="fcpxml">Final Cut Pro XML (ZIP)</option></select>
        </div>
        <fieldset id="apng-options" hidden disabled>
          <div class="apng-range">
            <label for="apng-from">First frame</label><label for="apng-to">Last frame</label>
            <input id="apng-from" type="number" min="0" step="1" value="0" required>
            <input id="apng-to" type="number" min="0" step="1" value="0" required>
          </div>
          <fieldset id="sprite-options" hidden disabled aria-label="Sprite sheet grid">
            <div class="apng-range">
              <label for="sprite-columns">Columns</label><label for="sprite-padding">Padding (px)</label>
              <input id="sprite-columns" type="number" min="1" max="600" step="1" inputmode="numeric" placeholder="Auto" aria-describedby="sprite-note">
              <input id="sprite-padding" type="number" min="0" max="16384" step="1" inputmode="numeric" value="0" required aria-describedby="sprite-note">
            </div>
            <p class="muted" id="sprite-note">Includes a PNG and TexturePacker JSON. Padding and empty cells stay transparent.</p>
            <p class="muted" id="sprite-speed" hidden>JSON frame timing is capped at 50 fps.</p>
          </fieldset>
          <fieldset id="lottie-options" hidden disabled aria-label="Lottie options">
            <div class="png-field" id="lottie-mode-field">
              <label for="lottie-mode">Output type</label>
              <select id="lottie-mode" aria-describedby="lottie-mode-note lottie-note">
                <option value="vector">Editable vectors</option><option value="frames">Rendered frames</option>
              </select>
            </div>
            <p class="muted" id="lottie-mode-note"></p>
            <p class="muted" id="lottie-note">Silent. Starts at frame 0. Up to 32 MiB.</p>
          </fieldset>
          <div class="png-field" id="apng-loop-field">
            <label for="apng-loop">Play count</label>
            <input id="apng-loop" aria-describedby="apng-loop-hint" type="number" min="0" max="4294967295" step="1" value="0" required>
          </div>
          <small id="apng-loop-hint" class="muted">0 repeats forever. Up to 32 MiB.</small>
          <p id="gif-note" class="muted" hidden>GIF uses up to 256 colors and hard-edged transparency. Choose a solid background for translucent artwork. Short delays can play slowly in some viewers.</p>
          <p id="gif-speed" class="muted" role="status" hidden></p>
        </fieldset>
        <div class="png-field" id="png-scale-field">
          <label for="png-scale">Scale</label>
          <select id="png-scale">${Array.from({length: 8}, (_, index) => {
            const scale = index + 1
            return `<option value="${scale}">${scale}×</option>`
          }).join('')}</select>
        </div>
        <div class="png-field" id="png-background-field">
          <label for="png-background">Background</label>
          <select id="png-background"><option value="transparent">Transparent</option><option value="solid">Solid color</option></select>
        </div>
        <div class="png-field" id="png-color-field" hidden>
          <label for="png-hex">Hex color</label>
          <div class="png-color">
            <input type="color" id="png-picker" aria-label="Pick background color" value="#ffffff">
            <input type="text" id="png-hex" aria-label="Hex color" placeholder="#RRGGBB"
              pattern="#[0-9A-Fa-f]{6}" maxlength="7" value="#FFFFFF" spellcheck="false" disabled required>
          </div>
        </div>
        <fieldset id="jpeg-options" hidden disabled>
          <div class="png-field" id="jpeg-board-field" hidden>
            <label for="jpeg-board">Artboard</label><select id="jpeg-board"></select>
          </div>
          <div class="png-field">
            <label for="jpeg-quality">Quality</label>
            <input id="jpeg-quality" type="number" min="1" max="100" step="1" value="90" required>
          </div>
          <div class="png-field">
            <label for="jpeg-background">Background</label>
            <select id="jpeg-background"><option value="white">White</option><option value="custom">Custom color</option></select>
          </div>
          <div class="png-field" id="jpeg-color-field" hidden>
            <label for="jpeg-hex">Hex color</label>
            <div class="png-color">
              <input type="color" id="jpeg-picker" aria-label="Pick JPEG background color" value="#ffffff">
              <input type="text" id="jpeg-hex" aria-label="JPEG background hex color" placeholder="#RRGGBB"
                pattern="#[0-9A-Fa-f]{6}" maxlength="7" value="#FFFFFF" spellcheck="false" disabled required>
            </div>
          </div>
          <p class="muted">JPEG compresses with some loss of detail and fills transparent areas with the background color.</p>
        </fieldset>
        <fieldset id="mov-options" hidden disabled>
          <div class="png-field" id="mov-board-field" hidden>
            <label for="mov-board">Artboard</label><select id="mov-board"></select>
          </div>
          <div class="png-field">
            <label for="mov-quality">Quality</label>
            <input id="mov-quality" type="number" min="1" max="100" step="1" value="90" required>
          </div>
          <div class="png-field">
            <label for="mov-background">Background</label>
            <select id="mov-background"><option value="black">Black</option><option value="custom">Custom color</option></select>
          </div>
          <div class="png-field" id="mov-color-field" hidden>
            <label for="mov-hex">Hex color</label>
            <div class="png-color">
              <input type="color" id="mov-picker" aria-label="Pick movie background color" value="#000000">
              <input type="text" id="mov-hex" aria-label="Movie background hex color" placeholder="#RRGGBB"
                pattern="#[0-9A-Fa-f]{6}" maxlength="7" value="#000000" spellcheck="false" disabled required>
            </div>
          </div>
          <div class="png-field" id="mov-audio-field">
            <label for="mov-audio">Audio</label>
            <select id="mov-audio"><option value="auto">Saved stereo mix</option><option value="none">Silent</option></select>
          </div>
          <p class="muted" id="mov-note"></p>
        </fieldset>
        <div id="otio-scope" hidden>
          <p><strong>Whole saved timeline</strong> with editable cuts, gaps and audio placement. The ZIP contains <code id="timeline-package-manifest"></code> and a <code>media/</code> folder.</p>
          <p>Includes full untrimmed sources, including unused frames and samples around cuts. Picture is recompressed as Motion JPEG.</p>
          <p id="timeline-package-audio"></p>
          <p>For straight cuts on image sequences. Transforms, effects and mix edits may prevent export. Up to 64 MiB.</p>
        </div>
        <output id="png-size" for="png-scale" aria-label="Output dimensions"></output>
        <output id="sprite-size" for="sprite-columns sprite-padding png-scale apng-from apng-to" aria-label="Sprite sheet dimensions" hidden></output>
        <p id="png-limit" class="png-warning" role="status" hidden></p>
        <p id="png-error" class="png-warning" role="alert" hidden></p>
        <p id="png-status" class="muted" role="status" hidden></p>
        <div class="png-actions">
          <button class="cta" id="png-download" type="submit">${icon('download')}Download PNG</button>
          <button id="apng-cancel" type="button" hidden>Cancel export</button>
        </div>
      </form>
    </section>
  </header>
  <div class="workspace">
    <aside id="layers" aria-label="Layers"></aside>
    <div id="stage" class="grid"><div id="plot"><div id="sheet" data-tool="select">
      <div class="boardlabel"><span>${escape(project.name)}</span><span id="dimensions"></span></div>
      <svg id="art" role="img" aria-label="${escape(project.name)} artboard"></svg>
      <img id="onion-overlay" alt="" aria-hidden="true" hidden>
      <svg id="point-overlay" aria-hidden="true"></svg>
      <svg id="type-baseline-overlay" aria-hidden="true"></svg>
      <svg id="brush-overlay" aria-hidden="true"></svg>
      <div id="box" hidden>${transformHandles}<small></small></div>
    </div></div><span class="visually-hidden" id="brush-keyboard-help">Move the brush with arrow keys. Shift moves ten pixels. Space applies a dab. Undo reverses the last stroke.</span>
    <span class="visually-hidden" id="clone-keyboard-help">Use the arrow keys to move the sample point. Press Space to set it, or Escape to cancel.</span>
    <div id="clone-tools" hidden><button type="button" id="clone-set-source" data-action="clone-source" aria-pressed="false">Set source</button>
      <button type="button" id="photo-mask-pixels" data-action="photo-mask-target:pixels" hidden>Edit pixels</button>
      <span id="clone-status" role="status"></span></div>
    <button type="button" id="draw-open-onion" data-action="onion-toggle" hidden
      title="Open this artboard in Video with onion skin (Alt+Shift+O)">${icon('onion-skin')}Onion skin in Video</button>
    <div id="tool-hint" hidden></div><div class="tools" aria-label="Canvas tools">${toolbar()}</div></div>
    ${audioStage()}
    ${docsStage()}
    ${sculptStage()}
    <aside id="inspector" aria-label="Inspector"></aside>
  </div>
  ${videoTransport()}
  <footer class="foot"><div class="cluster">${icon('hard-drive')}<span id="rev"></span></div>${separator}
    <span class="cluster location">${icon('layers')}<span id="count"></span></span>
    <label id="board-switcher" class="cluster" hidden>${icon('frame')}<select aria-label="Active artboard" id="active-board"></select></label>
    <span class="spacer"></span>
    <span class="keys"><button data-action="guide">${icon('terminal')} CLI setup</button></span>${separator}
    <div class="ctrl" id="artwork-zoom">${button('minus', 'minus', 'Zoom out')}<button class="pct" data-action="fit" title="Fit artboard"></button>${button('plus', 'plus', 'Zoom in')}</div>
  </footer>${arrangeDialog()}${prototypeDialog()}${paletteImportDialog()}${photoBrushSettings()}${photoStrokeReviewDialog()}${photoMaskDialog()}${sculptTextureEditorDialog()}${newRasterDialog()}${typeDialogs()}
  <dialog id="video-open-timeline-dialog" aria-labelledby="video-open-timeline-title">
    <h2 id="video-open-timeline-title">Open a timeline ZIP</h2>
    <div class="timeline-import-body" tabindex="0" role="region" aria-label="Timeline ZIP requirements">
      <p id="timeline-import-status" role="status" hidden></p>
      <p>Open straight cuts as a new project. Include <code>timeline.fcpxml</code> (Final Cut Pro XML 1.10) or <code>timeline.otio</code> (OpenTimelineIO) at the ZIP root, with sources in <code>media/</code>.</p>
      <ul class="timeline-import-sources">
        <li><strong>Picture</strong> Motion JPEG MOV. Final Cut Pro XML supports gaps and connected clips.</li>
        <li><strong>Sound</strong> Separate WAVs or stereo PCM16 from a MOV. Final Cut Pro XML includes the movie’s sound unless the clip is video-only. OpenTimelineIO preserves explicit picture–sound links.</li>
      </ul>
      <p>Up to 64 MiB. Decoded media must fit Liris project limits.</p>
    </div>
    <div class="line between timeline-import-actions">
      <button type="button" id="timeline-import-cancel">Cancel</button>
      <button class="cta" type="button" id="timeline-import-choose" autofocus>Choose ZIP…</button>
    </div>
    <input id="open-timeline-file" type="file" accept=".zip,application/zip,application/x-zip-compressed" hidden>
  </dialog></section>`
  setupArrange()
  setupPrototypePreview()
  setupPaletteImport()
  setupPhotoBrush()
  setupNewRaster()
  setupType()
  setupSheets()
  setupSlides()
  const menu = $('#project-menu')
  menu.addEventListener('beforetoggle', event => {
    if (event.newState === 'open') loadProjects()
  })
  $('#open-new-project').addEventListener('click', openNewProject)
  $('#import-svg').addEventListener('click', () => $('#svg-file').click())
  $('#svg-file').addEventListener('change', importSvg)
  $('#open-png-file').addEventListener('change', importPhoto)
  $('#place-png-file').addEventListener('change', placePhoto)
  $('#open-mov-file').addEventListener('change', importMov)
  setupTimelineImport()
  $('#open-wav-file').addEventListener('change', event => loadAudioFile(event, false))
  $('#place-wav-file').addEventListener('change', event => loadAudioFile(event, true))
  $('#open-doc-file').addEventListener('change', importDocs)
  $('#open-delimited-file').addEventListener('change', importDelimited)
  setupDocsMerge()
  setupSheetAttachment()
  setupSheetExport()
  $('#sculpt-texture-file').addEventListener('change', uploadSculptTexture)
  setupSculptTextureEditor()
  $('#open-obj-file').addEventListener('change', event => importSculptMesh(event, false))
  $('#place-obj-file').addEventListener('change', event => importSculptMesh(event, true))
  setupSculptViewport()
  setupCanvasFrames()
  setupSculptPng()
  let paperWidth
  new ResizeObserver(([entry]) => {
    if (entry.contentRect.width === paperWidth) return
    paperWidth = entry.contentRect.width
    const editor = $('#docs-text')
    if (editor) sizeDocsEditor(editor)
  }).observe($('#docs-paper'))
  $('#docs-stage').addEventListener('compositionstart', () => { docsComposing = true })
  $('#docs-stage').addEventListener('compositionend', () => { docsComposing = false; syncDocsFormat() })
  document.addEventListener('selectionchange', () => { if (mode === 'docs') syncDocsFormat() })
  $('#docs-format').addEventListener('mousedown', event => {
    if (event.target.closest('[data-action^="docs-format:"]')) event.preventDefault()
  })
  $('#audio-scrub').addEventListener('input', event => seekAudio(event.target.valueAsNumber))
  $('#audio-frame').addEventListener('change', event => {
    seekAudio(event.target.valueAsNumber)
    event.target.value = audioHead
  })
  $('#audio-zoom').addEventListener('change', event => {
    audioZoom = Number(event.target.value)
    $('#audio-grid').style.setProperty('--audio-zoom', audioZoom)
    const view = $('#audio-arrangement')
    view.scrollLeft = audioLength() ? $('#audio-grid').clientWidth * audioPosition() / audioLength() - view.clientWidth / 2 : 0
  })
  setupPngExport()
  setupVideoCut()
  setupMoviePlacement()
  setupVideoLanes()
  setupOnionPreview()
  setupVideoSequence()
  setupVideoWav()
  setupAudioBounce()
  setupBeats()
  setupMidiImport()
  $('#video-scrub').addEventListener('input', event => seekVideo(Number(event.target.value)))
  $('#video-frame').addEventListener('change', event => seekVideo(event.target.valueAsNumber))
  $('#active-board').addEventListener('change', event => {
    changeView(mode, event.target.value, 'pushState')
  })
  new ResizeObserver(() => { if (doc) drawPathOverlay() }).observe($('#sheet'))
}

function toggle(layer, key) {
  const locked = key === 'locked'
  const [action, symbol] = locked
    ? (layer.locked ? ['Unlock', 'lock'] : ['Lock', 'lock-open'])
    : (layer.visible ? ['Hide', 'eye'] : ['Show', 'eye-off'])
  return button(`${key}:${layer.id}`, symbol, `${action} ${escape(title(layer))}`,
    (locked ? layer.locked : !layer.visible) ? 'on' : '').replace('<button ',
    !locked && layer.locked ? '<button disabled ' : '<button ')
}

function layerControls() {
  const layer = displayedLayer(), index = layerIndex(layer)
  const unavailable = !layer || layer.locked || parents.has(layer.id)
  const controls = [
    ['duplicate', 'copy', 'Duplicate layer', 'Control+d Meta+d', unavailable],
    ['forward', 'chevron-up', 'Bring layer forward', 'Alt+ArrowUp', unavailable || index === doc.layers.length - 1],
    ['backward', 'chevron-down', 'Send layer backward', 'Alt+ArrowDown', unavailable || index === 0],
    ['delete', 'trash-2', linkedAudioForLayer(layer?.id) ? 'Unlink audio in Video before deleting' : 'Delete layer',
      'Delete Backspace', unavailable || Boolean(linkedAudioForLayer(layer?.id))],
  ]
  return `<div class="layer-controls" role="group" aria-label="Layer actions" tabindex="-1">
    ${controls.map(([action, glyph, label, key, disabled]) => button(
      'layer:' + action, glyph, `${label} (${key.split(' ')[0].replace('Arrow', '')})`
    ).replace('<button ', `<button aria-keyshortcuts="${key}" ${disabled ? 'disabled ' : ''}`)).join('')}
  </div>`
}

function closedPath(d) {
  let start, end, drawing = false
  const closed = () => !drawing || (start[0] === end[0] && start[1] === end[1])
  for (const {command, points} of segmentsOf(d)) {
    if (command === 'M') {
      if (!closed()) return false
      start = points[0]
      drawing = false
    } else if (command === 'Z') drawing = false
    else {
      end = points.at(-1)
      drawing = true
    }
  }
  return closed()
}

function booleanOperands() {
  if (groupPicks.size !== 2) return {problem: 'Select exactly two shapes to combine them.'}
  const members = doc.layers.filter(layer => groupPicks.has(layer.id))
  if (members.length !== 2 || members.some(layer => parents.has(layer.id))) {
    return {problem: 'Choose two layers at the top level for Boolean operations.'}
  }
  if (members.some(layer => layer.typography)) return {problem: 'Outline editable text before combining it with shapes.'}
  if (members.some(layer => layer.kind === 'raster')) return {problem: 'Choose vector shapes or paths to combine them.'}
  if (members.some(layer => layer.locked)) return {problem: 'Unlock both layers before combining them.'}
  if (members.some(layer => !layer.visible || !layer.opacity)) return {problem: 'Both layers must be visible to combine them.'}
  if (members.some(layer => layer.gradient)) return {problem: 'Both shapes need a solid fill or no fill before combining.'}
  if (members.some(layer => layer.kind === 'path' && layer.fill === 'none' && !closedPath(layer.d))) {
    return {problem: 'Close each unfilled path before combining it.'}
  }
  return {members}
}

function booleanTools({members, problem}) {
  return `<section class="boolean-tools" aria-label="Boolean operations">
    <h3>Combine shapes</h3>
    ${problem ? `<p class="muted">${problem}</p>` : `
      <dl><div><dt>Front</dt><dd title="${escape(title(members[1]))}">${escape(title(members[1]))}</dd></div>
        <div><dt>Back</dt><dd title="${escape(title(members[0]))}">${escape(title(members[0]))}</dd></div></dl>
      <div class="boolean-actions">
        ${booleanModes.map(([key,label,help]) => `<button type="button" data-action="boolean:${key}"
          title="${help}" aria-description="${help}">${label}</button>`).join('')}
      </div>
      <p class="muted">Replaces both layers with one editable path. Undo restores both.</p>
      ${booleanError ? `<p class="boolean-error" role="alert">${escape(booleanError)}</p>` : ''}
    `}
  </section>`
}

const supportsArrange = () => mode === 'draw' || mode === 'canvas'

function groupTools() {
  const problem = groupingProblem()
  const canGroup = mode !== 'canvas'
  const operands = mode === 'draw' && grouping && groupPicks.size === 2 ? booleanOperands() : null
  const count = groupPicks.size
  const hint = !count ? 'Choose layers or groups from the list.'
    : supportsArrange() ? `${count} picked. ${mode === 'canvas' && !problem ? 'Create a frame or use Arrange.' : 'Use Arrange to align or distribute.'}`
      : problem || 'Ready to group the selected items.'
  return `<div class="group-tools">
    <button type="button" data-action="group-mode" aria-pressed="${grouping}">${icon('layers-3')}${grouping ? 'Done' : 'Select multiple'}</button>
    ${grouping ? `${canGroup ? `<button type="button" data-action="group-create" title="${escape(problem || 'Group selected items')}" ${problem ? 'disabled' : ''}>Group</button>` : ''}
      ${mode === 'canvas' ? `<button type="button" id="canvas-frame-create" data-action="canvas-frame-create" title="${escape(problem || 'Arrange selected items in a frame')}" ${problem ? 'disabled' : ''}>Create frame</button>` : ''}
      ${supportsArrange() ? `<button type="button" data-action="arrange-open" aria-haspopup="dialog" ${count ? '' : 'disabled'}>Arrange…</button>` : ''}
      <p class="muted" role="status">${escape(hint)}</p>` : ''}
  </div>${operands ? booleanTools(operands) : ''}`
}

const arrangeLines = {
  horizontal: [['left', 'Left edges'], ['center', 'Horizontal centers'], ['right', 'Right edges']],
  vertical: [['top', 'Top edges'], ['center', 'Vertical centers'], ['bottom', 'Bottom edges']],
}
let arrangeRevision, arrangeWorking = false, arrangePanel
const arrangeNode = id => layers.get(id) || groups.get(id)
const arrangeOption = (value, label) => `<option value="${escape(value)}">${escape(label)}</option>`

function arrangeDialog() {
  return `<dialog id="arrange-dialog" aria-labelledby="arrange-heading">
    <div class="between"><h2 id="arrange-heading">Arrange artwork</h2>
      <button type="button" data-action="arrange-close" class="icon" aria-label="Close Arrange">${icon('x')}</button></div>
    <p id="arrange-count" class="muted"></p>
    <form id="arrange-form" novalidate>
      <fieldset>
        <div class="arrange-row"><label for="arrange-operation">Operation</label>
          <select id="arrange-operation" name="operation" autofocus><option value="align">Align</option><option value="distribute">Distribute</option></select></div>
        <div class="arrange-row"><label for="arrange-target">Relative to</label>
          <select id="arrange-target" name="target"><option value="selection">Selection bounds</option><option value="board">Artboard</option><option value="key">Key item</option></select></div>
        <div class="arrange-row" id="arrange-board-field" hidden><label for="arrange-board">Artboard</label>
          <select id="arrange-board" name="board"></select></div>
        <div class="arrange-row" id="arrange-key-field" hidden><label for="arrange-key">Keep fixed</label>
          <select id="arrange-key" name="key"></select></div>
        ${Object.keys(arrangeLines).map(axis => `<div class="arrange-row"><label for="arrange-${axis}">${axis[0].toUpperCase() + axis.slice(1)}</label>
          <select id="arrange-${axis}" name="${axis}"></select></div>`).join('')}
        <div class="arrange-row" id="arrange-spacing-field" hidden><label for="arrange-spacing">Spacing (px)</label>
          <input id="arrange-spacing" name="spacing" type="number" step="any" inputmode="decimal" value="16"></div>
        <p id="arrange-explain" class="muted"></p>
        <div class="arrange-actions"><button id="arrange-apply" type="submit" class="cta">Align</button>
          <button type="button" data-action="arrange-close">Done</button></div>
      </fieldset>
      <p id="arrange-problem" class="muted" role="status" hidden></p>
      <p id="arrange-error" role="alert" hidden></p>
      <p id="arrange-saved" class="muted" role="status" hidden></p>
      <button type="button" id="arrange-review" data-action="arrange-review" hidden>Review current selection</button>
    </form></dialog>`
}

function arrangeOptions(input, html, fallback = '') {
  const prior = input.options.length ? input.value : fallback
  if (input.dataset.options !== html) {
    input.dataset.options = html
    input.innerHTML = html
    input.value = [...input.options].some(option => option.value === prior) ? prior : fallback
  }
}

function arrangeProblem(ids, target, distribute, horizontal, vertical, spacing) {
  const minimum = target === 'board' ? (distribute ? 2 : 1) : distribute && target === 'selection' ? 3 : 2
  if (ids.length < minimum) return `Pick at least ${minimum} ${minimum === 1 ? 'item' : 'items'} for this operation.`
  if (ids.some(id => lockedNodes.has(id))) return 'Unlock the picked items and their children first.'
  const picked = new Set(ids)
  if (ids.some(id => {
    for (let parent = parents.get(id); parent; parent = parents.get(parent)) {
      if (picked.has(parent)) return true
    }
    return false
  })) return 'Pick a group or its contents. A group and its child cannot move independently in the same operation.'
  if (!horizontal && !vertical) return 'Choose at least one axis.'
  if (distribute && target === 'key' && !Number.isFinite(spacing)) return 'Enter a finite spacing value.'
  return ''
}

function syncArrange() {
  if (!$('#arrange-dialog').open) return null
  const form = $('#arrange-form'), fields = form.elements
  const ids = [...groupPicks]
  const operation = fields.operation.value, target = fields.target.value
  const distribute = operation === 'distribute', spaced = target === 'key' && distribute
  const stale = arrangeRevision !== doc.revision
  $('#arrange-count').textContent = `${ids.length} picked ${ids.length === 1 ? 'item' : 'items'}`
  $('#arrange-board-field').hidden = target !== 'board'
  $('#arrange-key-field').hidden = target !== 'key'
  $('#arrange-spacing-field').hidden = !spaced
  arrangeOptions(fields.board, artboards().map(board => arrangeOption(board.id, board.name)).join(''), activeBoard().id)
  arrangeOptions(fields.key, ids.map(id => {
    const label = nodeTitle(arrangeNode(id))
    return arrangeOption(id, label === id ? id : `${label} · ${id}`)
  }).join(''), ids[0])
  for (const [axis, entries] of Object.entries(arrangeLines)) {
    arrangeOptions(fields[axis], arrangeOption('', 'No change') + entries.map(entry => arrangeOption(...entry)).join('')
      + (distribute ? arrangeOption('gap', 'Equal gaps') : ''), axis === 'horizontal' ? 'center' : '')
  }
  const horizontal = fields.horizontal.value, vertical = fields.vertical.value
  const spacing = fields.spacing.valueAsNumber
  const problem = stale ? 'The project changed. Review the current selection before applying.'
    : arrangeProblem(ids, target, distribute, horizontal, vertical, spacing)
  const hint = target === 'key'
    ? spaced ? 'The key item stays fixed. Negative spacing can overlap items.' : 'The key item stays fixed.'
    : distribute
      ? target === 'board' ? 'The outer items sit at the artboard edges.' : 'The outer items stay in place.'
      : target === 'board' ? 'Items align to the chosen artboard.' : 'Items align to the bounds of the picked artwork.'
  $('#arrange-explain').textContent = hint
  $('#arrange-problem').textContent = problem
  $('#arrange-problem').hidden = !problem
  $('#arrange-review').hidden = !stale || arrangeWorking
  $('#arrange-apply').textContent = distribute ? 'Distribute' : 'Align'
  $('#arrange-apply').disabled = Boolean(problem) || arrangeWorking
  form.querySelector('fieldset').disabled = arrangeWorking
  if (problem) return null
  return {op: operation, ids, ...(horizontal ? {horizontal} : {}), ...(vertical ? {vertical} : {}),
    ...(target === 'board' ? {board: fields.board.value} : target === 'key' ? {key: fields.key.value} : {}),
    ...(spaced ? {spacing} : {})}
}

function openArrange(control) {
  if (!supportsArrange() || !grouping || !groupPicks.size || busy || pen || drag) return
  const dialog = $('#arrange-dialog'), fields = $('#arrange-form').elements
  arrangePanel = control.closest('aside')
  arrangeRevision = doc.revision
  fields.target.value = mode === 'canvas' || groupPicks.size === 1 ? 'board' : 'selection'
  $('#arrange-error').hidden = $('#arrange-saved').hidden = true
  dialog.showModal()
  syncArrange()
  fields.board.value = activeBoard().id
}

function setupArrange() {
  const dialog = $('#arrange-dialog'), form = $('#arrange-form')
  dialog.addEventListener('cancel', event => { if (arrangeWorking) event.preventDefault() })
  dialog.addEventListener('close', () => arrangePanel?.querySelector('[data-action="arrange-open"]:enabled')?.focus({preventScroll: true}))
  for (const event of ['change', 'input']) {
    form.addEventListener(event, () => {
      $('#arrange-error').hidden = $('#arrange-saved').hidden = true
      syncArrange()
    })
  }
  form.addEventListener('submit', async event => {
    event.preventDefault()
    if (arrangeWorking || busy || !grouping || !supportsArrange()) return
    const op = syncArrange()
    if (!op) return
    arrangeWorking = true
    $('#arrange-error').hidden = $('#arrange-saved').hidden = true
    syncArrange()
    const saved = await apply([op], arrangeRevision, message => {
      const error = $('#arrange-error')
      error.textContent = message
      error.hidden = false
    })
    arrangeWorking = false
    if (saved) {
      arrangeRevision = doc.revision
      const note = $('#arrange-saved')
      note.textContent = op.op === 'align' ? 'Aligned.' : 'Distributed.'
      note.hidden = false
    }
    syncArrange()
    $('#arrange-apply:not(:disabled)')?.focus({preventScroll: true})
  })
}

function list() {
  if (!doc.layers.length) return '<p class="empty-layers">No layers yet. Draw a shape or a path to get started.</p>'
  function row(id, depth = 0) {
    const group = groups.get(id), node = group || layers.get(id)
    const label = escape(nodeTitle(node)), tooltip = `${label} · ID ${escape(id)}`
    const layer = !group && node
    const active = id === (focusedGroup || selected()?.id)
    const mask = groups.get(parents.get(id))?.clip === id
    const on = groupPicks.has(id)
    const primary = grouping
      ? `data-action="group-pick:${id}" aria-pressed="${on}" aria-label="Select ${label}"`
      : `data-action="${group ? 'focus-group' : 'select'}:${id}" aria-pressed="${active}"`
    const expanded = group && !collapsed.has(id)
    return `<div class="row ${active && !grouping || on && grouping ? 'on' : ''} ${node.visible === false && !mask ? 'off' : ''}" style="--depth:${Math.min(depth, 6)};--col:${layer ? (layer.fill === 'none' ? layer.stroke : layer.fill) : 'var(--accent)'}">
      ${group ? button('collapse-group:' + id, expanded ? 'chevron-down' : 'chevron-right', `${expanded ? 'Collapse' : 'Expand'} ${label}`)
        .replace('<button ', `<button aria-expanded="${expanded}" `) : ''}
      <button type="button" class="pick" ${primary} ${mode === 'video' && group ? 'disabled' : ''} title="${tooltip}">${icon(grouping ? (on ? 'check' : 'square') : group ? 'folder-open' : mask ? 'scan' : glyph(node))}
        <span>${label}</span>${mask ? '<small class="mask-badge">Mask</small>' : node.typography ? '<small class="mask-badge">Text</small>' : ''}</button>
      ${layer && mode !== 'video' ? toggle(layer, 'locked') + toggle(layer, 'visible') : ''}
      ${layer && mode === 'video' && doc.timeline && onionEnabled ? onionLayerButton(layer) : ''}
    </div>${expanded ? group.members.slice().reverse().map(child => row(child, depth + 1)).join('') : ''}`
  }
  return `<div class="layerlist">${roots.slice().reverse().map(id => row(id)).join('')}</div>`
}

function affineEditor(node, open = false) {
  const n = (name, label, value, attrs = '') =>
    `<label class="field">${label}<input type="number" name="${name}" step="any" value="${value}" ${attrs} required></label>`
  const matrix = node.transform || [1, 0, 0, 1, 0, 0]
  const locked = lockedNodes.has(node.id)
  return `<details class="block affine-editor" ${open ? 'open' : ''}>
    <summary>Transform in parent</summary>
    ${locked ? '<p class="muted">Unlock the item and its children to transform it.</p>' : ''}
    <form data-transform="${node.id}">
      <fieldset ${locked ? 'disabled' : ''}>
        <div class="pair">${n('dx', 'Move X', 0)}${n('dy', 'Move Y', 0)}</div>
        <div class="pair">${n('rotation', 'Angle °', 0)}</div>
        <div class="pair">${n('sx', 'Scale X %', 100)}${n('sy', 'Scale Y %', 100)}</div>
        <div class="pair">${n('ox', 'Origin X', 0)}${n('oy', 'Origin Y', 0)}</div>
        <button type="submit" class="cta">Apply transform</button>
      </fieldset>
    </form>
    <output aria-label="Current transform matrix" title="Current transform matrix">${matrix.map(value => Number(value.toPrecision(6))).join(', ')}</output>
  </details>`
}

const blendNames = new Map([
  ['pass-through', 'Pass through'], ['normal', 'Normal'], ['multiply', 'Multiply'], ['screen', 'Screen'],
  ['overlay', 'Overlay'], ['darken', 'Darken'], ['lighten', 'Lighten'], ['color-dodge', 'Color dodge'],
  ['color-burn', 'Color burn'], ['hard-light', 'Hard light'], ['soft-light', 'Soft light'],
  ['difference', 'Difference'], ['exclusion', 'Exclusion'], ['hue', 'Hue'], ['saturation', 'Saturation'],
  ['color', 'Color'], ['luminosity', 'Luminosity'],
])
const nodeAppearanceDrafts = new Map()
const nodeNameEncoder = new TextEncoder()
const nameControlCharacters = /[\u0000-\u001f\u007f-\u009f]/

function nodeAppearanceValues(node) {
  return {
    name: node.name ?? '',
    blend: node.blend ?? (groups.has(node.id) ? 'pass-through' : 'normal'),
    opacity: String(Number(((node.opacity ?? 1) * 100).toPrecision(14))),
    visible: node.visible !== false,
  }
}

function nodeAppearance(node) {
  const group = groups.has(node.id), draft = nodeAppearanceDrafts.get(node.id), saved = nodeAppearanceValues(node)
  const {name, blend, opacity, visible} = {...saved, ...draft?.fields}
  const stale = draft && draft.revision !== doc.revision, locked = lockedNodes.has(node.id)
  return `<section class="block node-appearance" aria-label="${group ? 'Group' : 'Layer'} appearance">
    <h3>Appearance</h3>
    <form data-node-appearance="${node.id}" data-revision="${draft?.revision ?? doc.revision}">
      <fieldset ${locked ? 'disabled' : ''}>
        <label class="node-appearance-name">Name
          <input name="name" type="text" value="${escape(name)}" placeholder="Use default name" autocomplete="off"
            aria-describedby="node-appearance-id"></label>
        <small id="node-appearance-id" class="muted node-appearance-id" title="${escape(node.id)}">ID ${escape(node.id)}</small>
        <label class="node-appearance-field">Blend mode<select name="blend">
          ${[...blendNames].filter(([key]) => group || key !== 'pass-through').map(([key, label]) =>
            `<option value="${key}" ${key === blend ? 'selected' : ''}>${label}</option>`).join('')}
        </select></label>
        <div class="node-appearance-field">
          <label for="node-appearance-opacity">Opacity %</label><input id="node-appearance-opacity" name="opacity"
            type="number" min="0" max="100" step="any" value="${escape(opacity)}" required>
        </div>
        ${group ? `<label class="node-appearance-visible"><input type="checkbox" name="visible" ${visible ? 'checked' : ''}>Visible</label>` : ''}
      </fieldset>
      ${stale ? `<div class="node-appearance-conflict" role="status">
        <strong>The project changed while you were editing.</strong>
        <p>Saved name ${escape(saved.name || '(default)')}<br>Blend ${blendNames.get(saved.blend)} · Opacity ${escape(saved.opacity)}%
          ${group ? ' · ' + (saved.visible ? 'Visible' : 'Hidden') : ''}</p>
        <button type="button" data-action="review-node-appearance" ${locked ? 'disabled' : ''}>Review latest</button>
      </div>` : ''}
      <p data-node-appearance-error role="alert" hidden></p>
      <div class="node-appearance-actions">
        <button type="submit" class="cta" aria-label="Apply appearance" ${!draft || stale || locked || busy ? 'disabled' : ''}>Apply</button>
        <button type="button" data-action="discard-node-appearance" ${draft ? '' : 'hidden'}>Discard</button>
      </div>
    </form>
  </section>`
}

function nodeAppearanceError(form, message) {
  const error = form.querySelector('[data-node-appearance-error]')
  error.textContent = message
  error.hidden = !message
}

function validateNodeAppearance(fields) {
  if (fields.name != null && (nameControlCharacters.test(fields.name) || nodeNameEncoder.encode(fields.name).length > 512)) {
    return 'Use up to 512 UTF-8 bytes without control characters.'
  }
  if (fields.opacity != null && (!fields.opacity || !Number.isFinite(Number(fields.opacity)) ||
      Number(fields.opacity) < 0 || Number(fields.opacity) > 100)) return 'Enter an opacity from 0 to 100%.'
  return ''
}

function rememberNodeAppearance(input) {
  const form = input.closest('[data-node-appearance]')
  if (!form) return false
  const id = form.dataset.nodeAppearance, node = groups.get(id) || layers.get(id)
  if (!node || busy || lockedNodes.has(id)) return true
  const saved = nodeAppearanceValues(node)
  if (!Object.hasOwn(saved, input.name)) return true
  const draft = nodeAppearanceDrafts.get(id) ?? {revision: Number(form.dataset.revision), fields: {}}
  const value = input.type === 'checkbox' ? input.checked : input.value
  if (draft.revision === doc.revision && (value === saved[input.name] ||
    input.name === 'opacity' && value !== '' && Number(value) === Number(saved.opacity))) delete draft.fields[input.name]
  else draft.fields[input.name] = value
  if (Object.keys(draft.fields).length) nodeAppearanceDrafts.set(id, draft)
  else nodeAppearanceDrafts.delete(id)
  const error = validateNodeAppearance(draft.fields)
  nodeAppearanceError(form, error)
  form.querySelector('[type=submit]').disabled = !nodeAppearanceDrafts.has(id) || draft.revision !== doc.revision || Boolean(error)
  form.querySelector('[data-action="discard-node-appearance"]').hidden = !nodeAppearanceDrafts.has(id)
  return true
}

async function applyNodeAppearance(form) {
  const id = form.dataset.nodeAppearance, draft = nodeAppearanceDrafts.get(id)
  if (!draft || busy || drag || lockedNodes.has(id)) return
  if (draft.revision !== doc.revision) { say('Review the latest appearance before applying edits'); return }
  const error = validateNodeAppearance(draft.fields)
  if (error) { nodeAppearanceError(form, error); return }
  const patch = {op: 'set', id, ...draft.fields}
  if (patch.opacity != null) patch.opacity = Number(patch.opacity) / 100
  for (const control of form.elements) control.disabled = true
  if (await apply([patch], draft.revision) && nodeAppearanceDrafts.get(id) === draft) nodeAppearanceDrafts.delete(id)
  if (mode === 'draw' || mode === 'photo') {
    panels()
    if (!nodeAppearanceDrafts.has(id)) $('#inspector [data-node-appearance] [name="name"]:enabled')?.focus({preventScroll: true})
  }
}

function reviewNodeAppearance(form, discard) {
  if (!form || busy) return
  const id = form.dataset.nodeAppearance, draft = nodeAppearanceDrafts.get(id)
  if (!draft) return
  if (discard) nodeAppearanceDrafts.delete(id)
  else if (!lockedNodes.has(id)) draft.revision = doc.revision
  panels()
  const entry = $('#inspector [data-node-appearance]')
  entry?.querySelector(discard ? '[name="name"]:enabled' : '[type=submit]:enabled')?.focus({preventScroll: true})
}

const canvasFrameDrafts = new Map()
window.addEventListener('beforeunload', event => {
  if (!canvasFrameDrafts.size && !canvasFrameItemDrafts.size) return
  event.preventDefault()
  event.returnValue = ''
})
let canvasFrameTargets, canvasFrameGesture, canvasFrameError = ''
const canvasFrameEdges = ['top','right','bottom','left']
const canvasFrameChoices = {
  direction: [['row','Row'],['column','Column'],['grid','Grid']],
  justify: [['start','Start'],['center','Center'],['end','End'],['between','Space between'],['around','Space around'],['evenly','Space evenly']],
  align: [['start','Start'],['center','Center'],['end','End']],
  lines: [['packed','Packed'],['between','Space between']],
}
const canvasFrameWrapDefaults = {wrap:false,line_gap:0,lines:'packed',columns:2,rows:2,column_tracks:[],row_tracks:[]}
const canvasFrameShape = group => {
  const direct = group?.frame
  if (!direct) {
    const [x,y,width,height] = canvasFrameBounds(group?.members ?? [], group?.id)
    return {x,y,width,height,gap:0,direction:'row',justify:'start',align:'start',
      hug_width:false,hug_height:false,top:0,right:0,bottom:0,left:0,...canvasFrameWrapDefaults}
  }
  return {...canvasFrameWrapDefaults,...direct, ...Object.fromEntries(canvasFrameEdges.map((edge,index) => [edge,direct.padding?.[index] ?? 0]))}
}

function canvasFrameBounds(ids, parent) {
  const art = $('#art')
  const origin = worldMatrices.get(parent)?.inverse() ?? new DOMMatrix()
  const targetFor = id => canvasFrameTargets?.revision === doc.revision ? canvasFrameTargets.nodes.get(id) : null
  let bounds = null
  const visit = id => {
    const group = groups.get(id), layer = layers.get(id)
    if (group?.visible === false || layer?.visible === false) return
    const world = origin.multiply(worldMatrices.get(id) ?? new DOMMatrix())
    let geometry
    if (group?.frame) {
      const {x,y,width,height} = group.frame
      geometry = transformedBounds({getBBox:()=>({x,y,width,height})}, world)
    } else if (group) {
      for (const child of group.clip ? [group.clip] : group.members) visit(child)
      return
    } else if (layer) {
      const target = targetFor(id)
      geometry = target ? geometryBounds(layer,target,art,world) : transformedBounds({getBBox: () => layer},world)
    }
    if (!geometry?.every(Number.isFinite)) return
    const [x,y,width,height] = geometry
    if (!bounds) bounds = [x,y,x+width,y+height]
    else bounds = [Math.min(bounds[0],x),Math.min(bounds[1],y),Math.max(bounds[2],x+width),Math.max(bounds[3],y+height)]
  }
  ids.forEach(visit)
  if (!bounds) return [0,0,100,100]
  const [x,y,right,bottom] = bounds
  return [roundCoordinate(x),roundCoordinate(y),Math.max(1,roundCoordinate(right-x)),Math.max(1,roundCoordinate(bottom-y))]
}

function missingCanvasFrameDrafts() {
  return [...canvasFrameDrafts].filter(([id])=>!groups.has(id))
}

function recoverCanvasFrameDrafts() {
  const missing = missingCanvasFrameDrafts(), itemDrafts = missingCanvasFrameItemDrafts()
  return missing.length || itemDrafts.length ? `<details class="block">
    <summary>Drafts from removed frames or items</summary>
    <label class="canvas-frame-field">Saved draft text<textarea readonly rows="4">${escape(JSON.stringify(Object.fromEntries(
      [...missing,...itemDrafts].map(([id,draft])=>[id,draft.fields])),null,2))}</textarea></label>
    <button type="button" data-action="canvas-frame-discard-missing">Discard these drafts</button>
  </details>` : ''
}

function canvasFrameGapHint(values) {
  if (!['between','around','evenly'].includes(values.justify)) return ''
  const axis = values.direction === 'row' ? 'width' : 'height'
  return values['hug_' + axis] ? `Gap contributes to the hugged ${axis}.` : `Distributes extra ${axis} automatically.`
}

const canvasFrameItemDrafts = new Map(), canvasFrameItemPicks = new Map(), canvasFrameItemsOpen = new Set()
let canvasFrameItemError = ''
const frameItemDraftKey = (parent, child) => JSON.stringify([parent,child])
const frameItemMembers = group => group.members.filter(id => id !== group.clip)
const frameItemCurrent = group => {
  const members = frameItemMembers(group), selected = canvasFrameItemPicks.get(group.id)
  return members.includes(selected) ? selected : members[0]
}

function canvasFrameItemCanFill(id,axis) {
  const layer = layers.get(id), group = groups.get(id), node = layer || group
  const [a,b,c,d] = node?.transform ?? [1,0,0,1]
  return a === 1 && b === 0 && c === 0 && d === 1 &&
    (layer?.kind === 'rectangle' || layer?.kind === 'ellipse' || Boolean(group?.frame && (!axis || !group.frame['hug_'+axis])))
}

function savedCanvasFrameItem(group,id) {
  return group.frame_items && Object.hasOwn(group.frame_items,id) ? group.frame_items[id] : undefined
}

function canvasFrameItemValues(group,id,draft) {
  return {fill_width:false,fill_height:false,absolute:false,
    ...savedCanvasFrameItem(group,id),...draft?.fields}
}

function canvasFrameItemHint(group,id,values) {
  if (values.absolute) return 'This item keeps its current position and size when the frame reflows.'
  if (!canvasFrameItemCanFill(id)) return 'Fill requires an unscaled rectangle, ellipse, or nested frame.'
  const nested = groups.get(id)?.frame
  if (nested?.hug_width && nested?.hug_height) return 'Set a fixed axis on the nested frame before enabling Fill.'
  const axes = group.frame.direction === 'grid' ? ['width','height'] : [group.frame.direction === 'column' ? 'height' : 'width']
  const filled = axes.filter(axis=>values['fill_'+axis] && group.frame['hug_'+axis])
  if (filled.length === 2) return 'Fill fixes both parent dimensions at their current sizes.'
  const [axis] = filled
  if (axis)
    return `Fill fixes the parent’s ${axis} at ${Number(group.frame[axis].toPrecision(6))} px.`
  return ''
}

function canvasFrameItemGridControls(saved,draft) {
  const value = (name,fallback) => draft?.fields[name] ?? fallback
  const coordinate = (axis,label) => `<label class="canvas-frame-field">${label}
    <input id="canvas-frame-item-${axis}" name="${axis}" type="number" min="1" max="128" step="1" inputmode="numeric" placeholder="Auto"
      aria-describedby="canvas-frame-item-grid-help" value="${escape(value(axis,saved?.[axis] == null ? '' : saved[axis]+1))}"></label>`
  const span = (axis,label) => `<label class="canvas-frame-field">${label}
    <input id="canvas-frame-item-${axis}_span" name="${axis}_span" type="number" min="1" max="128" step="1" inputmode="numeric" placeholder="1"
      value="${escape(value(axis+'_span',saved?.[axis+'_span'] ?? 1))}"></label>`
  const align = (axis,label) => `<label class="canvas-frame-field">${label}
    <select id="canvas-frame-item-${axis}" name="${axis}">
      ${[['','Inherit'],...canvasFrameChoices.align].map(([key,text])=>`<option value="${key}"
        ${value(axis,saved?.[axis] ?? '') === key ? 'selected' : ''}>${text}</option>`).join('')}
    </select></label>`
  return `<div class="canvas-frame-item-grid" role="group" aria-labelledby="canvas-frame-item-grid-title">
    <h4 id="canvas-frame-item-grid-title">Grid placement</h4>
    <div class="canvas-frame-item-grid-pair">${coordinate('column','Column')}${coordinate('row','Row')}</div>
    <div class="canvas-frame-item-grid-pair">${span('column','Column span')}${span('row','Row span')}</div>
    <div class="canvas-frame-item-grid-pair">${align('horizontal','Horizontal')}${align('vertical','Vertical')}</div>
    <p id="canvas-frame-item-grid-help" class="muted">Positions start at 1. Leave either blank for Auto. Setting both reserves cells first and can overlap another item. Rows extend as needed. Columns clamp to fit.</p>
  </div>`
}

function canvasFrameItemInspector(group) {
  if (!group.frame) return ''
  const members = frameItemMembers(group), id = frameItemCurrent(group)
  const key = frameItemDraftKey(group.id,id), draft = canvasFrameItemDrafts.get(key)
  const saved = savedCanvasFrameItem(group,id), values = canvasFrameItemValues(group,id,draft)
  const stale = draft && draft.revision !== doc.revision
  const savedPlacement = ['column','row'].map(axis=>`${axis} ${saved?.[axis] == null ? 'Auto' : saved[axis]+1}`).join(', ')
  const placementSummary = group.frame.direction === 'grid'
    ? ` Saved grid placement is ${savedPlacement}, span ${saved?.column_span ?? 1} × ${saved?.row_span ?? 1}.` : ''
  const locked = id && lockedNodes.has(id)
  const canFill = canvasFrameItemCanFill(id)
  const hint = id ? canvasFrameItemHint(group,id,values) : ''
  const axes = ['width','height']
  const controls = axis => {
    const label = axis === 'width' ? 'Width' : 'Height'
    const axisCanFill = canFill && canvasFrameItemCanFill(id,axis)
    const limits = ['min','max'].map(which => {
      const name = which+'_'+axis
      const prefix = which === 'min' ? 'Minimum' : 'Maximum'
      return `<label class="canvas-frame-field">${which === 'min' ? 'Min' : 'Max'}
        <input type="number" name="${name}" id="canvas-frame-item-${name}" aria-label="${prefix} ${axis}"
          placeholder="None" min="0" step="any" value="${escape(values[name] ?? '')}" ${values.absolute || !values['fill_'+axis] ? 'disabled' : ''}></label>`
    }).join('')
    return `<div class="canvas-frame-item-axis">
      <label class="canvas-frame-field">${label}<select name="fill_${axis}" id="canvas-frame-item-${axis}" aria-label="Item ${axis} sizing"
        ${!axisCanFill || values.absolute ? 'disabled' : ''}>
        <option value="false" ${values['fill_'+axis] ? '' : 'selected'}>Fixed</option>
        <option value="true" ${values['fill_'+axis] ? 'selected' : ''}>Fill</option>
      </select></label>
      ${values['fill_'+axis] && !values.absolute ? limits : ''}
    </div>`
  }
  return `<details class="canvas-frame-items" data-frame-items="${escape(group.id)}" ${canvasFrameItemsOpen.has(group.id) ? 'open' : ''}>
    <summary>Item sizing</summary>
    ${id ? `<label class="canvas-frame-field canvas-frame-members">Direct item<select id="canvas-frame-item-member">
      ${members.map(member=>`<option value="${escape(member)}" ${member===id?'selected':''}>${escape(nodeTitle(arrangeNode(member)))}</option>`).join('')}
    </select></label>
    <form id="canvas-frame-item-form" data-parent="${escape(group.id)}" data-id="${escape(id)}" data-revision="${draft?.revision ?? doc.revision}">
      <fieldset ${locked ? 'disabled' : ''}>
        <label class="canvas-frame-absolute"><input type="checkbox" name="absolute" id="canvas-frame-item-absolute"
          ${values.absolute ? 'checked' : ''}> Absolute <span>Skip layout</span></label>
        ${axes.map(controls).join('')}
        ${group.frame.direction === 'grid' && !values.absolute ? canvasFrameItemGridControls(saved,draft) : ''}
        <p class="muted" id="canvas-frame-item-hint" ${hint ? '' : 'hidden'}>${hint}</p>
        <div class="canvas-frame-actions">
          <button type="submit" id="canvas-frame-item-apply" class="cta" ${!draft || stale ? 'disabled' : ''}>Apply item</button>
          <button type="button" id="canvas-frame-item-reset" data-action="canvas-frame-item-reset" ${!saved || draft ? 'disabled' : ''}>Reset item</button>
          <button type="button" id="canvas-frame-item-discard" data-action="canvas-frame-item-discard" ${draft ? '' : 'hidden'}>Discard</button>
          ${stale ? '<button type="button" id="canvas-frame-item-review" data-action="canvas-frame-item-review">Review latest</button>' : ''}
        </div>
      </fieldset>
      <p class="muted" id="canvas-frame-item-status" role="status" ${locked || stale || canvasFrameItemError ? '' : 'hidden'}>${escape(canvasFrameItemError || (locked
        ? 'Unlock this item and its children to edit sizing.'
        : stale ? `Project changed. Saved sizing is ${saved?.absolute ? 'Absolute' : (saved?.fill_width ? 'Fill' : 'Fixed')+' width, '+(saved?.fill_height ? 'Fill' : 'Fixed')+' height'}.${placementSummary}` : ''))}</p>
    </form>` : '<p class="muted">This frame has no items available for layout.</p>'}
  </details>`
}

function canvasFrameItemTarget(form) {
  if (mode !== 'canvas' || busy || drag || pen || !form) return null
  const {parent,id} = form.dataset, group = groups.get(parent)
  if (!group?.frame || focusedGroup !== parent || !frameItemMembers(group).includes(id) || lockedNodes.has(id)) return null
  return {group,id,key:frameItemDraftKey(parent,id)}
}

function rememberCanvasFrameItem(field) {
  if (field.id === 'canvas-frame-item-member') {
    if (!busy && groups.get(focusedGroup)?.frame) {
      canvasFrameItemPicks.set(focusedGroup,field.value)
      canvasFrameItemError = ''
      panels()
    }
    return true
  }
  const form = field.closest('#canvas-frame-item-form')
  if (!form || !field.name) return false
  const target = canvasFrameItemTarget(form)
  if (!target) return true
  const {key} = target
  const draft = canvasFrameItemDrafts.get(key) ?? {revision:Number(form.dataset.revision),fields:{}}
  draft.fields[field.name] = field.name === 'absolute' ? field.checked : field.name.startsWith('fill_') ? field.value === 'true' : field.value
  canvasFrameItemDrafts.set(key,draft)
  canvasFrameItemError = ''
  if (field.name === 'absolute' || field.name.startsWith('fill_')) panels()
  else {
    if (draft.revision === doc.revision) {
      $('#canvas-frame-item-status').hidden = true
      $('#canvas-frame-item-apply').disabled = false
    }
    $('#canvas-frame-item-reset').disabled = true
    $('#canvas-frame-item-discard').hidden = false
  }
  return true
}

function canvasFrameItemGridChange(saved,draft) {
  const fields = draft?.fields ?? {}, overrides = {}
  for (const name of ['column','row','column_span','row_span']) {
    const isIndex = !name.endsWith('_span')
    if (!Object.hasOwn(fields,name)) {
      if (saved?.[name] !== undefined) overrides[name] = saved[name]
      continue
    }
    if (fields[name] === '') continue
    const value = Number(fields[name])
    if (!Number.isInteger(value) || value < 1 || value > 128) throw Error('Enter whole grid positions and spans from 1 to 128.')
    if (isIndex || value !== 1) overrides[name] = isIndex ? value - 1 : value
  }
  for (const axis of ['horizontal','vertical']) {
    const value = fields[axis] ?? saved?.[axis]
    if (canvasFrameChoices.align.some(([key])=>key===value)) overrides[axis] = value
  }
  return overrides
}

function canvasFrameItemChange(group,id,draft) {
  const values = canvasFrameItemValues(group,id,draft)
  const grid = canvasFrameItemGridChange(savedCanvasFrameItem(group,id),draft)
  if (values.absolute) return {op:'set_frame_item',id,absolute:true,...grid}
  const change = {op:'set_frame_item',id,fill_width:values.fill_width,fill_height:values.fill_height,...grid}
  if (['width','height'].some(axis=>change['fill_'+axis] && !canvasFrameItemCanFill(id,axis)))
    throw Error('Fill needs supported artwork or a fixed axis on a nested frame.')
  for (const axis of ['width','height']) {
    if (!values['fill_'+axis]) continue
    for (const which of ['min','max']) {
      const name = which+'_'+axis, value = values[name]
      if (value == null || value === '') continue
      const number = Number(value)
      if (!Number.isFinite(number) || number < 0 || which === 'max' && number === 0)
        throw Error('Use nonnegative minimums and positive maximums.')
      change[name] = number
    }
    if (change['min_'+axis] > change['max_'+axis]) throw Error(`Minimum ${axis} must be at most its maximum.`)
  }
  return change
}

async function saveCanvasFrameItem(form,reset = false) {
  const target = canvasFrameItemTarget(form)
  if (!target || Number(form.dataset.revision) !== doc.revision) return
  const {group,id,key} = target, draft = canvasFrameItemDrafts.get(key)
  if (reset ? draft || !savedCanvasFrameItem(group,id) : !draft) return
  let change
  try {
    change = reset ? {op:'clear_frame_item',id} : canvasFrameItemChange(group,id,draft)
  } catch (error) {
    canvasFrameItemError = error.message
    panels()
    return
  }
  canvasFrameItemError = ''
  if (await apply([change], Number(form.dataset.revision), error=>{canvasFrameItemError=error}))
    canvasFrameItemDrafts.delete(key)
  if (mode === 'canvas') { panels(); draw() }
}

function canvasFrameItemAction(action) {
  const form = $('#canvas-frame-item-form'), target = canvasFrameItemTarget(form)
  if (!target) return
  if (action === 'canvas-frame-item-reset') { saveCanvasFrameItem(form,true); return }
  const draft = canvasFrameItemDrafts.get(target.key)
  if (!draft) return
  if (action === 'canvas-frame-item-discard') canvasFrameItemDrafts.delete(target.key)
  if (action === 'canvas-frame-item-review') draft.revision = doc.revision
  canvasFrameItemError = ''
  panels()
  const focus = $('#canvas-frame-item-apply:enabled') ?? $('#canvas-frame-item-member')
  focus?.focus({preventScroll:true})
}

function missingCanvasFrameItemDrafts() {
  return [...canvasFrameItemDrafts].filter(([key])=>{
    const [parent,id] = JSON.parse(key), group = groups.get(parent)
    return !group?.frame || !frameItemMembers(group).includes(id)
  })
}

const canvasFrameLineGapLabel = values => values.direction === 'column' ? 'Column gap (px)' : 'Row gap (px)'

function canvasFrameWrapHint(values) {
  if (!values.wrap || values.direction === 'grid') return ''
  if (values.direction === 'column' ? values.hug_height : values.hug_width) {
    return values.direction === 'column' ? 'Use a fixed height to wrap into columns.' : 'Use a fixed width to wrap into rows.'
  }
  return ''
}

const canvasGridTrackText = tracks => Array.isArray(tracks) ? tracks.join(' ') : tracks

const canvasGridDetails = new Map()

function canvasGridFields(values,id) {
  const track = (axis,label) => `<label class="canvas-frame-field">${label}
    <input id="canvas-frame-${axis}_tracks" name="${axis}_tracks" type="text" spellcheck="false"
      aria-describedby="canvas-frame-grid-help" value="${escape(canvasGridTrackText(values[axis+'_tracks']))}"></label>`
  return `<div class="canvas-frame-pair">
    <label class="canvas-frame-field">Columns<input id="canvas-frame-columns" name="columns" type="number" min="1" max="128" step="1" value="${escape(values.columns)}" required></label>
    <label class="canvas-frame-field">Rows<input id="canvas-frame-rows" name="rows" type="number" min="1" max="128" step="1" value="${escape(values.rows)}" required></label>
  </div><details id="canvas-frame-grid-tracks" ${(canvasGridDetails.get(id) ?? Boolean(canvasGridTrackText(values.column_tracks) || canvasGridTrackText(values.row_tracks))) ? 'open' : ''}>
    <summary id="canvas-frame-grid-tracks-summary">Custom track sizes</summary>
    ${track('column','Column sizes')}${track('row','Row sizes')}
    <p id="canvas-frame-grid-help" class="muted">Leave blank for equal tracks. Enter one size per track, separated by spaces, such as <code>80 auto 2fr</code>. Extra rows use 1fr.</p>
  </details>`
}

function canvasGridTracks(raw,count,label) {
  const entries = Array.isArray(raw) ? raw : raw.trim().split(/[\s,]+/).filter(Boolean)
  if (entries.length && entries.length !== count) throw Error(`Enter ${count} ${label} sizes or leave the field blank.`)
  return entries.map(entry=>{
    if (entry === 'auto') return entry
    const match = /^(\+?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?)(fr)?$/.exec(String(entry))
    if (!match || !Number.isFinite(Number(match[1])) || Number(match[1]) <= 0)
      throw Error('Use positive pixel sizes, auto, or positive weights such as 2fr.')
    const size = Number(match[1])
    if (!match[2] && size > 4294967295) throw Error('A fixed track can be up to 4,294,967,295 pixels.')
    return match[2] ? String(entry) : size
  })
}

function canvasFrameInspector(group) {
  const draft = canvasFrameDrafts.get(group.id), saved = canvasFrameShape(group)
  const values = {...saved,...draft?.fields}
  const grid = values.direction === 'grid'
  const locked = lockedNodes.has(group.id), stale = draft && draft.revision !== doc.revision
  const number = (name,label,min) => `<label class="canvas-frame-field"><span id="canvas-frame-${name}-label">${label}</span>
    <input id="canvas-frame-${name}" name="${name}" type="number" step="any" ${min === undefined ? '' : `min="${min}"`}
      value="${escape(values[name])}" ${values['hug_'+name] ? 'readonly' : ''} ${name === 'line_gap' ? 'placeholder="0"' : 'required'}></label>`
  const select = (name,label) => `<label class="canvas-frame-field">${label}<select id="canvas-frame-${name}" name="${name}">
    ${(grid && name === 'justify' ? canvasFrameChoices[name].slice(0,3) : canvasFrameChoices[name])
      .map(([key,text])=>`<option value="${key}" ${values[name]===key?'selected':''}>${text}</option>`).join('')}</select></label>`
  const size = (axis,label) => `<div class="canvas-frame-size">${number(axis,label,0)}
    <select id="canvas-frame-hug_${axis}" name="hug_${axis}" aria-label="${label} sizing">
      <option value="false" ${!values['hug_'+axis]?'selected':''}>Fixed</option>
      <option value="true" ${values['hug_'+axis]?'selected':''} title="Fit visible items and padding">Hug</option>
    </select></div>`
  return `<section class="block canvas-frame-inspector" aria-label="Frame layout">
    <h3 id="canvas-frame-heading" tabindex="-1">${escape(nodeTitle(group))}</h3>
    <p class="muted">${group.frame ? group.members.length + ' direct items' : 'Add layout to this group to arrange its direct items.'}</p>
    ${canvasFrameItemInspector(group)}
    <form id="canvas-frame-form" data-id="${escape(group.id)}" data-revision="${draft?.revision ?? doc.revision}">
      <fieldset ${locked ? 'disabled' : ''}>
        <div class="canvas-frame-section" role="group" aria-label="Position and size">
          <h4>Position &amp; size</h4>
          <div class="canvas-frame-pair">${number('x','X')}${number('y','Y')}</div>
          <div class="canvas-frame-pair canvas-frame-sizes">${size('width','Width')}${size('height','Height')}</div>
        </div>
        <div class="canvas-frame-section" role="group" aria-label="${grid ? 'Grid layout' : 'Alignment'}">
          <h4>${grid ? 'Grid layout' : 'Alignment'}</h4>
          <div class="canvas-frame-pair">${select('direction','Direction')}${select('align',grid ? 'Vertical' : 'Across layout')}</div>
          ${select('justify',grid ? 'Horizontal' : 'Along layout')}
          ${grid ? canvasGridFields(values,group.id) : ''}
        </div>
        <div class="canvas-frame-section" role="group" aria-label="Spacing and padding">
          <h4>Spacing</h4>
          ${grid ? `<div class="canvas-frame-pair">${number('gap','Column gap (px)')}${number('line_gap','Row gap (px)')}</div>` : `
          <div class="canvas-frame-gap">${number('gap','Item gap (px)')}
            <p class="muted" id="canvas-frame-gap-hint" ${canvasFrameGapHint(values) ? '' : 'hidden'}>${canvasFrameGapHint(values)}</p>
          </div>
          <label class="canvas-frame-wrap"><input id="canvas-frame-wrap" name="wrap" type="checkbox"
            aria-controls="canvas-frame-wrap-settings" ${values.wrap ? 'checked' : ''}> Wrap items</label>
          <fieldset id="canvas-frame-wrap-settings" ${values.wrap ? '' : 'hidden disabled'} aria-label="Wrapping settings">
            ${number('line_gap',canvasFrameLineGapLabel(values))}
            ${select('lines','Line distribution')}
          </fieldset>
          <p class="muted" id="canvas-frame-wrap-hint" ${canvasFrameWrapHint(values) ? '' : 'hidden'}>${canvasFrameWrapHint(values)}</p>`}
          <h4 class="canvas-frame-padding-title">Padding</h4>
          <div class="canvas-frame-padding" role="group" aria-label="Padding in pixels">
            ${canvasFrameEdges.map(edge=>number(edge,edge[0].toUpperCase()+edge.slice(1),0)).join('')}
          </div>
        </div>
        <div class="canvas-frame-actions">
          <button id="canvas-frame-apply" type="submit" class="cta" ${stale || group.frame && !draft ? 'disabled' : ''}>${group.frame ? 'Apply layout' : 'Add layout'}</button>
          ${group.frame ? `<button id="canvas-frame-clear" type="button" data-action="canvas-frame-clear" ${draft ? 'disabled' : ''}>Clear layout</button>` : ''}
          <button id="canvas-frame-discard" type="button" data-action="canvas-frame-discard" ${draft ? '' : 'hidden'}>Discard draft</button>
          ${stale ? '<button id="canvas-frame-review" type="button" data-action="canvas-frame-review">Review latest</button>' : ''}
        </div>
      </fieldset>
      <p id="canvas-frame-status" class="muted" role="status" ${stale || locked || canvasFrameError ? '' : 'hidden'}>${escape(canvasFrameError || (stale
        ? `The project changed. Saved layout is ${saved.direction}, ${saved.width} × ${saved.height} px, gap ${saved.gap} px. ${saved.wrap ? `Wrap is on with a line gap of ${saved.line_gap} px.` : 'Wrap is off.'}`
        : locked ? 'Unlock the group and its items to edit layout.' : ''))}</p>
    </form>
  </section>`
}

function canvasFramePayload(id, values) {
  const number = name => values[name] === '' ? NaN : Number(values[name])
  const dimensions = ['x','y','width','height','gap'].map(number)
  const padding = canvasFrameEdges.map(number)
  const wrap = values.wrap ?? false
  const lineGap = values.line_gap == null || values.line_gap === '' ? 0 : number('line_gap')
  if (!Number.isFinite(lineGap) || !dimensions.every(Number.isFinite) || dimensions[2] <= 0 || dimensions[3] <= 0 ||
    !padding.every(value => Number.isFinite(value) && value >= 0)) return null
  const [x,y,width,height,gap] = dimensions
  const change = {op:'set_frame',id,x,y,width,height,gap,direction:values.direction,padding,
    justify:values.justify,align:values.align,hug_width:values.hug_width,hug_height:values.hug_height,
    wrap,line_gap:lineGap,lines:values.lines ?? 'packed'}
  const columns = Number(values.columns ?? 2), rows = Number(values.rows ?? 2)
  const grid = values.direction === 'grid'
  const wantsTracks = axis => canvasGridTrackText(values[axis+'_tracks'] ?? []).trim().length > 0
  if (grid || columns !== 2 || rows !== 2 || wantsTracks('column') || wantsTracks('row')) {
    if (![columns,rows].every(count=>Number.isInteger(count) && count >= 1 && count <= 128))
      throw Error('Use 1 to 128 columns and rows.')
    const columnTracks = canvasGridTracks(values.column_tracks ?? [],columns,'column')
    const rowTracks = canvasGridTracks(values.row_tracks ?? [],rows,'row')
    if (columns !== 2) change.columns = columns
    if (rows !== 2) change.rows = rows
    if (columnTracks.length) change.column_tracks = columnTracks
    if (rowTracks.length) change.row_tracks = rowTracks
  }
  return change
}

function rememberCanvasFrame(field) {
  const form = field.closest('#canvas-frame-form')
  if (!form || !field.name) return false
  const {id,revision} = form.dataset, group = groups.get(id)
  if (!group || lockedNodes.has(id) || busy) return true
  const draft = canvasFrameDrafts.get(id) ?? {revision:Number(revision),fields:{}}
  draft.fields[field.name] = field.name === 'wrap' ? field.checked
    : field.name.startsWith('hug_') ? field.value === 'true' : field.value
  canvasFrameDrafts.set(id,draft)
  canvasFrameError = ''
  if (draft.revision === doc.revision) {
    $('#canvas-frame-status').hidden = true
    $('#canvas-frame-apply').disabled = false
  }
  $('#canvas-frame-discard').hidden = false
  if ($('#canvas-frame-clear')) $('#canvas-frame-clear').disabled = true
  if (field.name.startsWith('hug_')) form.elements[field.name.slice(4)].readOnly = field.value === 'true'
  if (field.name === 'direction') {
    panels()
    return true
  }
  const values = {direction:'row',...canvasFrameWrapDefaults,...group.frame,...draft.fields}
  if (values.direction === 'grid') return true
  const hint = $('#canvas-frame-gap-hint'), wrapHint = $('#canvas-frame-wrap-hint')
  hint.textContent = canvasFrameGapHint(values)
  hint.hidden = !hint.textContent
  const settings = $('#canvas-frame-wrap-settings')
  settings.hidden = settings.disabled = !values.wrap
  $('#canvas-frame-line_gap-label').textContent = canvasFrameLineGapLabel(values)
  wrapHint.textContent = canvasFrameWrapHint(values)
  wrapHint.hidden = !wrapHint.textContent
  return true
}

async function saveCanvasFrame(change, revision, draft) {
  if (mode !== 'canvas' || busy || drag || pen || revision !== doc.revision ||
    focusedGroup !== change.id || lockedNodes.has(change.id)) return
  canvasFrameError = ''
  if (await apply([change],revision,error=>{canvasFrameError=error}) && draft)
    canvasFrameDrafts.delete(change.id)
  if (mode === 'canvas') { panels(); draw() }
}

function applyCanvasFrame(form) {
  const group = groups.get(form.dataset.id)
  if (!group) return
  const draft = canvasFrameDrafts.get(group.id)
  let change
  try {
    change = canvasFramePayload(group.id,{...canvasFrameShape(group),...draft?.fields})
  } catch (error) {
    canvasFrameError = error.message
    panels()
    return
  }
  if (!change) {
    canvasFrameError = 'Enter positive dimensions, finite coordinates and gaps, and nonnegative padding.'
    panels()
    return
  }
  saveCanvasFrame(change,Number(form.dataset.revision),draft)
}

async function createCanvasFrame() {
  if (mode !== 'canvas' || busy || drag || pen || groupingProblem()) return
  const id = uniqueLayerId('frame')
  const parent = groups.get(parents.get(groupPicks.values().next().value))
  const members = (parent?.members || roots).filter(member=>groupPicks.has(member))
  const [x,y,width,height] = canvasFrameBounds(members,parent?.id)
  const layout = canvasFramePayload(id,{x,y,width,height,gap:0,direction:'row',
    justify:'start',align:'start',hug_width:false,hug_height:false,top:0,right:0,bottom:0,left:0})
  if (await apply([{op:'group',id,members},layout],doc.revision)) {
    grouping = false
    groupPicks.clear()
    focusGroup(id)
  }
}

function canvasFrameAction(action) {
  const group = groups.get(focusedGroup)
  if (mode !== 'canvas' || !group || busy || drag || pen) return
  const draft = canvasFrameDrafts.get(group.id)
  if (action === 'canvas-frame-clear' && group.frame && !draft && !lockedNodes.has(group.id)) {
    const form = $('#canvas-frame-form')
    saveCanvasFrame({op:'clear_frame',id:group.id},Number(form.dataset.revision))
    return
  }
  if (action === 'canvas-frame-discard') canvasFrameDrafts.delete(group.id)
  if (action === 'canvas-frame-review' && draft && !lockedNodes.has(group.id)) draft.revision = doc.revision
  canvasFrameError = ''
  panels()
  $('#canvas-frame-apply:enabled, #canvas-frame-direction')?.focus()
}

function drawCanvasFrame(art) {
  if (mode !== 'canvas' || grouping) return
  const group = groups.get(focusedGroup)
  if (!group?.frame) return
  const matrix = worldMatrices.get(group.id), saved = group.frame
  const frame = canvasFrameGesture?.id === group.id ? canvasFrameGesture.values : saved
  const {x,y,width,height} = frame
  const layer = svgEl('g', {'data-canvas-frame-boundary':'', 'pointer-events':'none'})
  const outline = {x,y,width,height,transform:svgMatrix(matrixValues(matrix)),
    fill:'none','stroke-dasharray':'6 3','vector-effect':'non-scaling-stroke'}
  layer.append(svgEl('rect',{...outline,stroke:'#143f3a','stroke-width':3}),
    svgEl('rect',{...outline,stroke:'#4cdbc8','stroke-width':1.5}))
  const screen = art.getScreenCTM(), scale = screen && Math.hypot(screen.a,screen.b)
  if (scale && !busy && !lockedNodes.has(group.id) && !canvasFrameDrafts.has(group.id) && !(saved.hug_width && saved.hug_height)) {
    const point = matrix.transformPoint({x:x+width,y:y+height}), size = 12/scale, hit = 26/scale
    const grip = svgEl('g',{'data-action':'canvas-frame-resize',role:'button',tabindex:0,
      'aria-label':'Resize frame. Enter opens numeric sizing.'})
    grip.append(svgEl('rect',{x:point.x-hit/2,y:point.y-hit/2,width:hit,height:hit,fill:'transparent','pointer-events':'all'}))
    grip.append(svgEl('rect',{x:point.x-size/2,y:point.y-size/2,width:size,height:size,
      rx:2/scale,fill:'#abfff1',stroke:'#122c2b','stroke-width':1.5,'vector-effect':'non-scaling-stroke'}))
    layer.append(grip)
  }
  art.append(layer)
}

function cancelCanvasFrameResize() {
  const gesture = canvasFrameGesture
  if (!gesture) return false
  canvasFrameGesture = null
  const stage = $('#stage')
  if (stage.hasPointerCapture(gesture.pointer)) stage.releasePointerCapture(gesture.pointer)
  return true
}

function setupCanvasFrames() {
  const stage = $('#stage')
  stage.addEventListener('pointerdown',event=>{
    if (!event.target.closest('[data-action=canvas-frame-resize]') || event.button !== 0 || busy || drag || canvasFrameGesture) return
    const group = groups.get(focusedGroup), screen = $('#art').getScreenCTM()
    if (!group?.frame || !screen) return
    const inverse = DOMMatrix.fromMatrix(screen).multiply(worldMatrices.get(group.id)).inverse()
    if (!matrixValues(inverse).every(Number.isFinite)) return
    const origin = inverse.transformPoint({x:event.clientX,y:event.clientY})
    canvasFrameGesture = {id:group.id,revision:doc.revision,pointer:event.pointerId,inverse,origin,
      initial:canvasFrameShape(group),values:canvasFrameShape(group)}
    stage.setPointerCapture(event.pointerId)
    event.target.closest('[data-action=canvas-frame-resize]').focus({preventScroll:true})
    event.preventDefault()
    event.stopImmediatePropagation()
  },true)
  stage.addEventListener('pointermove',event=>{
    const gesture = canvasFrameGesture
    if (!gesture || gesture.pointer !== event.pointerId) return
    const point = gesture.inverse.transformPoint({x:event.clientX,y:event.clientY})
    const {initial,origin,values} = gesture
    if (!initial.hug_width) values.width = Math.max(.001,roundCoordinate(initial.width+point.x-origin.x))
    if (!initial.hug_height) values.height = Math.max(.001,roundCoordinate(initial.height+point.y-origin.y))
    draw()
  })
  for (const type of ['pointerup','pointercancel','lostpointercapture']) stage.addEventListener(type,event=>{
    const gesture = canvasFrameGesture
    if (!gesture || gesture.pointer !== event.pointerId) return
    canvasFrameGesture = null
    if (stage.hasPointerCapture(event.pointerId)) stage.releasePointerCapture(event.pointerId)
    const changed = gesture.values.width !== gesture.initial.width || gesture.values.height !== gesture.initial.height
    const payload = changed && canvasFramePayload(gesture.id,gesture.values)
    if (event.type === 'pointerup' && payload && gesture.revision === doc.revision) saveCanvasFrame(payload,gesture.revision)
    else draw()
  })
  stage.addEventListener('keydown',event=>{
    const resize = event.target.closest('[data-action=canvas-frame-resize]')
    if (resize && (event.key === 'Enter' || event.key === ' ')) {
      event.preventDefault()
      event.stopPropagation()
      showCanvasFrameSizing()
    }
  })
}

function showCanvasFrameSizing() {
  tab = 'frame'
  panels()
  $('#inspector').classList.add('show')
  $('#canvas-frame-width:not([readonly]), #canvas-frame-height:not([readonly])')?.focus()
}

function groupProperties(group) {
  const locked = lockedNodes.has(group.id)
  const masks = group.members.filter(id => layers.has(id) && layers.get(id).kind !== 'raster')
  return `<div class="block group-inspector"><h3 tabindex="-1" title="${escape(nodeTitle(group))}">${escape(nodeTitle(group))}</h3>
    <p class="muted">${group.members.length} direct items${locked ? ' · Contains locked layers' : ''}</p>
    <button type="button" data-action="ungroup:${group.id}" ${locked || group.clip ? 'disabled' : ''}>Ungroup</button>
    ${group.clip ? '<p class="muted">Clear the clip before ungrouping.</p>' : ''}
  </div>
  ${nodeAppearance(group)}
  <div class="block group-inspector"><h3>Clipping</h3>
    ${masks.length ? '<p class="muted">Choosing a mask clears its fill and stroke.</p>' : ''}
    ${masks.length ? `<label class="field clip-field">Mask layer
      <select aria-label="Mask layer" data-clip="${group.id}" ${locked ? 'disabled' : ''}>
        <option value="" ${group.clip ? 'disabled' : ''}>Choose a direct layer</option>
        ${masks.map(id => `<option value="${id}" ${group.clip === id ? 'selected' : ''}>${escape(nodeTitle(layers.get(id)))}</option>`).join('')}
      </select></label>` : '<p class="muted">A direct vector shape or path can mask a group.</p>'}
    ${group.clip ? `<div class="pair">
      <button type="button" data-action="reveal-mask:${group.clip}">Edit mask</button>
      <button type="button" data-action="unclip:${group.id}" ${locked ? 'disabled' : ''}>Clear clip</button>
    </div>` : ''}
  </div>${affineEditor(group, true)}`
}

function field(layer, key, label, attributes = '') {
  return `<label class="field">${label}<input data-key="${key}" aria-label="${label}" type="number" step="any" ${attributes} value="${layer[key]}" ${layer.locked ? 'disabled' : ''}></label>`
}

function paint(layer, key, label) {
  const value = layer[key] || 'none'
  const color = value === 'none' ? '#000000' : value.length === 4
    ? '#' + [...value.slice(1)].map(char => char.repeat(2)).join('') : value
  return `<label class="field"><input type="color" aria-label="Pick ${label.toLowerCase()} color" value="${color}" data-key="${key}" ${layer.locked ? 'disabled' : ''}><input type="text" aria-label="${label} color" maxlength="7" value="${value}" data-key="${key}" ${layer.locked ? 'disabled' : ''}></label>`
}

const adjustmentOptions = [
  ['exposure', 'Exposure'], ['posterize', 'Posterize'], ['threshold', 'Threshold'],
  ['desaturate', 'Desaturate'], ['invert', 'Invert'],
]
const adjustmentFields = {
  exposure: {key: 'stops', label: 'Stops', min: -20, max: 20, step: 'any'},
  posterize: {key: 'levels', label: 'Levels', min: 2, max: 255, step: 1},
  threshold: {key: 'level', label: 'Threshold level', min: 1, max: 255, step: 1},
}
const adjustmentValues = {exposure: '1', posterize: '8', threshold: '128'}
let adjustmentKind = 'exposure', adjustmentDraft = null

function rasterAdjustments(layer) {
  const pending = adjustmentDraft?.id === layer.id ? adjustmentDraft : null
  const revision = pending?.revision ?? doc.revision
  const stale = revision !== doc.revision
  if (layer.raster.sequence) return `<section class="block raster-adjustments" aria-label="Image sequence">
    <h3>Image sequence</h3>
    <p class="muted">${layer.raster.sequence.frames.length} frames. Edit timing in Video. Painting, erasing, cloning onto this layer, and pixel adjustments are unavailable.</p>
  </section>`
  return `<section class="block raster-adjustments" aria-label="Image adjustments">
    <h3>Adjustments</h3>
    <form data-raster-adjust="${layer.id}" data-revision="${revision}">
      <fieldset ${layer.locked ? 'disabled' : ''}>
        <div class="adjustment-field">
          <label for="adjustment-kind">Effect</label>
          <select id="adjustment-kind" name="kind">${adjustmentOptions.map(([key, label]) =>
            `<option value="${key}" ${adjustmentKind === key ? 'selected' : ''}>${label}</option>`).join('')}</select>
        </div>
        ${Object.entries(adjustmentFields).map(([kind, {label, min, max, step}]) => `
          <div class="adjustment-field" data-adjustment-field="${kind}" ${kind === adjustmentKind ? '' : 'hidden'}>
            <label for="adjust-${kind}">${label}<small>${min} to ${max}</small></label>
            <input id="adjust-${kind}" type="number" name="${kind}" value="${escape(adjustmentValues[kind])}"
              min="${min}" max="${max}" step="${step}" required ${kind === adjustmentKind ? '' : 'disabled'}>
          </div>`).join('')}
        <div class="adjustment-actions">
          <button type="submit" name="intent" value="apply" class="cta" aria-label="Apply adjustment">Apply</button>
          <button type="submit" name="intent" value="reset" formnovalidate ${layer.raster.original ? '' : 'disabled'}
            title="Restore the original pixels and remove brush strokes and adjustments">Reset to original</button>
        </div>
      </fieldset>
    </form>
    ${stale ? `<div class="adjustment-stale">
      <p role="status">The project changed while you were editing. Review the image before applying.</p>
      <button type="button" data-action="review-adjust:${layer.id}">Use latest pixels</button>
    </div>` : ''}
    <p class="muted">${layer.locked ? 'Unlock this layer to adjust it.' : 'Undo reverses the last edit. Reset restores the original pixels and clears strokes and adjustments.'}</p>
  </section>`
}

let photoMaskTarget, photoMaskDecision, photoMaskBrushColor = '#000000'
const photoMaskMaxFeather = 1000
const photoMaskFeather = mask => mask?.feather ?? 0
const photoMaskPreviewAsset = mask => photoMaskFeather(mask) > 0 && pngAssetPath(mask.feather_asset) ? mask.feather_asset : mask.asset

function photoMaskInspector(layer) {
  const {mask, sequence} = layer.raster
  if (sequence) return ''
  const locked = lockedNodes.has(layer.id)
  const id = escape(layer.id)
  const selected = photoMaskTarget === layer.id
  const feather = photoMaskFeather(mask)
  const sliderMax = feather > 100 ? photoMaskMaxFeather : 100
  return `<section class="block photo-layer-mask" aria-labelledby="photo-mask-heading">
    <h3 id="photo-mask-heading">Layer mask</h3>
    ${!mask ? `<form id="photo-mask-add" data-layer-id="${id}" data-revision="${doc.revision}">
      <label class="visually-hidden" for="photo-mask-from">Initial mask</label>
      <select id="photo-mask-from" name="from" ${locked ? 'disabled' : ''}>
        <option value="reveal">Reveal all</option><option value="hide">Hide all</option><option value="alpha" title="Move image transparency into the mask and start a new Reset to original baseline">From image alpha</option>
      </select>
      <button type="submit" ${locked ? 'disabled' : ''}>Add mask</button>
    </form>
    <p id="photo-mask-add-help" class="muted">${locked ? 'Unlock this layer to add a mask.' : 'Hide parts of the image with an editable mask.'}</p>`
    : `<div id="photo-mask-target" role="group" aria-label="Brush and eraser target">
      <button data-action="photo-mask-target:pixels" type="button" aria-pressed="${!selected}">Image pixels</button>
      <button data-action="photo-mask-target:mask" type="button" aria-pressed="${selected}" ${locked ? 'disabled' : ''}>Mask</button>
    </div>
    <div class="photo-mask-values" data-layer-id="${id}" data-revision="${doc.revision}">
      <label><input id="photo-mask-enabled" type="checkbox" ${mask.enabled ? 'checked' : ''} ${locked ? 'disabled' : ''}> Enabled</label>
      <label class="photo-mask-density" for="photo-mask-density">Density
        <input id="photo-mask-density" type="number" min="0" max="100" step="any" inputmode="decimal"
          value="${Number((mask.density * 100).toPrecision(12))}" ${locked ? 'disabled' : ''}>%
      </label>
      <div class="photo-mask-feather">
        <label for="photo-mask-feather">Feather</label>
        <input id="photo-mask-feather-slider" aria-label="Feather slider" aria-valuetext="${feather} pixels"
          type="range" min="0" max="${sliderMax}" step="0.1" value="${feather}" ${locked ? 'disabled' : ''}>
        <span><input id="photo-mask-feather" aria-label="Feather in pixels" type="number" min="0" max="${photoMaskMaxFeather}"
          step="any" inputmode="decimal" value="${feather}" ${locked ? 'disabled' : ''}> px</span>
      </div>
    </div>
    <div class="photo-mask-actions">
      <button data-action="photo-mask-resolve:remove" type="button" ${locked ? 'disabled' : ''}>Remove mask…</button>
      <button data-action="photo-mask-resolve:apply" type="button" ${locked ? 'disabled' : ''}>Apply mask…</button>
    </div>
    <p class="muted">Brush and Eraser can edit the mask. White reveals, black hides. Eraser reveals. Other retouch tools edit image pixels.</p>`}
  </section>`
}

function photoMaskDialog() {
  return `<dialog id="photo-mask-dialog" aria-labelledby="photo-mask-dialog-title">
    <h2 id="photo-mask-dialog-title"></h2>
    <p id="photo-mask-dialog-copy"></p>
    <p id="photo-mask-error" role="status" hidden></p>
    <form class="line between" id="photo-mask-confirm">
      <button type="button" id="photo-mask-cancel">Cancel</button>
      <button type="submit" class="cta" id="photo-mask-confirm-button"></button>
    </form>
  </dialog>`
}

function canEditPhotoMask(layer) {
  return mode === 'photo' && !busy && !drag && layer?.kind === 'raster' && !layer.raster.sequence && !lockedNodes.has(layer.id)
}

function selectPhotoMaskTarget(value) {
  const layer = displayedLayer()
  if (mode !== 'photo' || drag || busy || value === 'mask' && (!layer?.raster?.mask || !canEditPhotoMask(layer))) return
  photoMaskTarget = value === 'mask' ? layer.id : null
  panels()
  if (value === 'mask' && !['brush', 'eraser'].includes(tool)) setTool('brush')
  else draw()
  const selected = $('#photo-mask-target [aria-pressed="true"]')
  if (selected?.getClientRects().length) selected.focus({preventScroll: true})
  else if (isPhotoBrush()) $('#stage').focus({preventScroll: true})
}

function showPhotoMaskDecision(intent) {
  const layer = displayedLayer()
  if (!canEditPhotoMask(layer) || !layer.raster.mask || !['apply', 'remove'].includes(intent)) return
  const applyMask = intent === 'apply'
  const wording = applyMask ? 'Apply mask' : 'Remove mask'
  photoMaskDecision = {id: layer.id, revision: doc.revision, intent, opener: document.activeElement}
  $('#photo-mask-dialog-title').textContent = wording
  $('#photo-mask-confirm-button').textContent = wording
  $('#photo-mask-dialog-copy').textContent = applyMask && layer.raster.mask.enabled
    ? 'Bake the mask into the image and use the result as the new Reset to original baseline. Undo restores the editable mask.'
    : applyMask ? 'The mask is disabled. Applying it will discard it and keep the image pixels. Undo restores the mask.'
      : 'Discard the editable mask and reveal the underlying image. Undo restores the mask.'
  $('#photo-mask-error').hidden = true
  $('#photo-mask-confirm-button').disabled = false
  $('#photo-mask-dialog').showModal()
  $('#photo-mask-cancel').focus()
}

function setupPhotoMask() {
  const dialog = $('#photo-mask-dialog')
  $('#photo-mask-cancel').addEventListener('click', () => dialog.close())
  dialog.addEventListener('cancel', event => { if (photoMaskDecision?.working) event.preventDefault() })
  dialog.addEventListener('close', () => {
    const decision = photoMaskDecision
    const opener = decision?.opener
    photoMaskDecision = null
    if (decision?.saved) {
      const stage = $('#stage')
      const focus = stage.hasAttribute('tabindex') ? stage : $('.tools button.active') || $('.tools button')
      focus?.focus({preventScroll: true})
      return
    }
    const replacement = opener?.isConnected ? opener
      : opener?.dataset.action && `[data-action="${CSS.escape(opener.dataset.action)}"]`
    const focus = typeof replacement === 'string' ? $(replacement) : replacement
    const fallback = $('#photo-mask-from') || $('#stage')
    const destination = focus ?? fallback
    destination.focus({preventScroll: true})
  })
  $('#photo-mask-confirm').addEventListener('submit', async event => {
    event.preventDefault()
    const target = photoMaskDecision
    if (!target || target.working || busy) return
    const status = $('#photo-mask-error'), confirm = $('#photo-mask-confirm-button'), cancel = $('#photo-mask-cancel')
    const layer = layers.get(target.id)
    if (target.revision !== doc.revision || !canEditPhotoMask(layer) || !layer.raster.mask) {
      status.textContent = 'The saved layer changed. Close this dialog and review the current mask.'
      status.hidden = false
      confirm.disabled = true
      return
    }
    target.working = confirm.disabled = cancel.disabled = true
    const saved = await apply([{op: target.intent === 'apply' ? 'apply_mask' : 'remove_mask', id: target.id}],
      target.revision, message => { status.textContent = message; status.hidden = false })
    target.working = cancel.disabled = false
    if (saved) {
      target.saved = true
      dialog.close()
    } else confirm.disabled = target.revision !== doc.revision
  })
}

const gradientDrafts = new Map()
const gradientSelectedStops = new Map()
const gradientGeometry = {
  linear: [['x1', 'Start X', 0], ['y1', 'Start Y', 0], ['x2', 'End X', 1], ['y2', 'End Y', 0]],
  radial: [['cx', 'Center X', .5], ['cy', 'Center Y', .5], ['r', 'Radius', .5], ['fx', 'Focus X'], ['fy', 'Focus Y']],
}
const gradientKinds = {solid: 'Solid', linear: 'Linear', radial: 'Radial'}
const gradientColor = /^#(?:[0-9a-f]{3}|[0-9a-f]{6})$/i
const gradientUnits = ['objectBoundingBox', 'userSpaceOnUse']
const gradientSpreads = ['pad', 'repeat', 'reflect']
const colorForPicker = color => gradientColor.test(color)
  ? (color.length === 4 ? '#' + [...color.slice(1)].map(character => character.repeat(2)).join('') : color)
  : '#000000'
const gradientPercent = value => Number((100 * value).toPrecision(14))
const gradientStatus = draft => draft && draft.revision !== doc.revision
  ? 'Review the latest fill before applying this draft.' : gradientProblem(draft)

function gradientStopOffset(gradient, id) {
  return Math.max(0, Math.min(gradient.stops.length - 1, gradientSelectedStops.get(id) || 0))
}

function gradientValue(gradient, key, fallback) {
  return gradient[key] !== undefined ? gradient[key] : key === 'fx' ? (gradient.cx ?? .5)
    : key === 'fy' ? (gradient.cy ?? .5) : fallback
}

function gradientProblem(draft) {
  if (!draft) return ''
  if (draft.kind === 'solid') return gradientColor.test(draft.solid) || draft.solid === 'none'
    ? '' : 'Use a hex color or none.'
  const gradient = draft.gradient
  for (const [key, label, fallback] of gradientGeometry[gradient.kind]) {
    const value = gradientValue(gradient, key, fallback)
    if (!Number.isFinite(value) || key === 'r' && value <= 0) return key === 'r' ? 'Enter a radius greater than zero.' : `Enter a finite value for ${label}.`
  }
  if (gradient.stops.some((stop, index) => !Number.isFinite(stop.offset) || stop.offset < 0 || stop.offset > 1
    || index > 0 && stop.offset < gradient.stops[index - 1].offset)) return 'Use nondecreasing stop positions from 0 to 100%.'
  if (gradient.stops.some(stop => !gradientColor.test(stop.color))) return 'Use a hex color at each stop.'
  if (gradient.stops.some(stop => stop.opacity !== undefined && (!Number.isFinite(stop.opacity) || stop.opacity < 0 || stop.opacity > 1))) {
    return 'Use stop opacity from 0 to 100%.'
  }
  return ''
}

function gradientCss(gradient) {
  const stops = gradient.stops.map(stop => {
    const color = colorForPicker(stop.color)
    const alpha = Math.round(255 * Math.max(0, Math.min(stop.opacity ?? 1, 1))).toString(16).padStart(2, '0')
    const position = Number.isFinite(stop.offset) ? gradientPercent(Math.max(0, Math.min(stop.offset, 1))) : 0
    return color + alpha + ' ' + position + '%'
  })
  return 'linear-gradient(90deg, ' + stops.join(', ') + ')'
}

function gradientControl(name, current, options) {
  return `<select name="${name}">${options.map(([value, label]) =>
    `<option value="${value}" ${value === current ? 'selected' : ''}>${label}</option>`).join('')}</select>`
}

function gradientStops(gradient, id) {
  const selected = gradientStopOffset(gradient, id), stop = gradient.stops[selected]
  const percentInput = (id, key, label, value) => `<label for="${id}">${label}<input id="${id}" name="${key}" type="number" min="0" max="100"
    step="any" value="${Number.isFinite(value) ? gradientPercent(value) : ''}" required></label>`
  return `<div class="gradient-strip" aria-hidden="true">
    <div class="gradient-strip-color" data-gradient-strip style="background-image:${gradientCss(gradient)}"></div>
    <div class="gradient-stop-markers">${gradient.stops.map((item, i) =>
      `<button type="button" tabindex="-1" data-action="gradient-pick:${i}" class="${i === selected ? 'current' : ''}"
        style="--offset:${Number.isFinite(item.offset) ? gradientPercent(Math.min(1, Math.max(0, item.offset))) : 0}%;--stop-color:${colorForPicker(item.color)}"></button>`).join('')}</div>
  </div>
  <label class="gradient-field" for="gradient-stop">Stop<select id="gradient-stop" name="stop">
    ${gradient.stops.map((item, i) => `<option value="${i}" ${i === selected ? 'selected' : ''}>${i + 1} · ${Number.isFinite(item.offset) ? gradientPercent(item.offset) + '%' : 'Invalid'}</option>`).join('')}
  </select></label>
  <div class="gradient-color-field"><label for="gradient-color">Color</label>
    <div class="gradient-color-inputs">
      <input id="gradient-picker" name="picker" type="color" aria-label="Pick stop color" value="${colorForPicker(stop.color)}">
      <input id="gradient-color" name="color" type="text" maxlength="7" value="${escape(stop.color)}" autocomplete="off" spellcheck="false">
    </div>
  </div>
  <div class="gradient-numbers">
    ${percentInput('gradient-offset', 'offset', 'Position %', stop.offset)}
    ${percentInput('gradient-opacity', 'stop-opacity', 'Opacity %', stop.opacity === undefined ? 1 : stop.opacity)}
  </div>
  <div class="gradient-actions">
    <button type="button" data-action="gradient-add" ${gradient.stops.length >= 64 ? 'disabled' : ''}>${icon('plus')}Add stop</button>
    <button type="button" data-action="gradient-remove" class="icon" aria-label="Remove selected stop" title="Remove selected stop" ${gradient.stops.length <= 2 ? 'disabled' : ''}>${icon('trash-2')}</button>
    <button type="button" data-action="gradient-reverse">Reverse</button>
  </div>`
}

function gradientGeometryFields(gradient) {
  return `<details class="gradient-geometry">
    <summary>Geometry</summary>
    <label class="gradient-field">Coordinates
      ${gradientControl('units', gradient.units ?? 'objectBoundingBox', [['objectBoundingBox', 'Object bounds'], ['userSpaceOnUse', 'Artwork coordinates']])}
    </label>
    <label class="gradient-field">Spread
      ${gradientControl('spread', gradient.spread ?? 'pad', [['pad', 'Pad'], ['repeat', 'Repeat'], ['reflect', 'Reflect']])}
    </label>
    ${gradient.kind === 'linear' && (gradient.units ?? 'objectBoundingBox') === 'objectBoundingBox' ? `<div class="gradient-actions gradient-directions" aria-label="Gradient direction" role="group">
      <button type="button" data-action="gradient-direction:right">Right</button>
      <button type="button" data-action="gradient-direction:down">Down</button>
      <button type="button" data-action="gradient-direction:diagonal">Diagonal</button>
    </div>` : ''}
    <div class="gradient-numbers">${gradientGeometry[gradient.kind].map(([key, label, fallback]) => {
      const value = gradientValue(gradient, key, fallback)
      const optional = key === 'fx' || key === 'fy'
      const input = optional && gradient[key] === undefined ? '' : Number.isFinite(value) ? value : ''
      return `<label>${label}<input type="number" name="${key}" step="any" value="${input}"
        ${optional ? 'placeholder="Center"' : 'required'}></label>`
    }).join('')}</div>
    ${gradient.transform ? `<div class="gradient-matrix">
      <small>Gradient transform</small><output>${gradient.transform.join(', ')}</output>
      <button type="button" data-action="gradient-reset-transform">Reset transform</button>
    </div>` : ''}
  </details>`
}

function fillEditor(layer) {
  const draft = gradientDrafts.get(layer.id), kind = draft?.kind ?? layer.gradient?.kind ?? 'solid'
  const gradient = draft?.gradient ?? layer.gradient
  const stale = draft && draft.revision !== doc.revision
  const validation = gradientStatus(draft)
  return `<section class="block fill-editor" aria-label="Fill"><h3>Fill</h3>${paintTokenTag(layer,'fill')}
    <form data-gradient-form="${layer.id}" data-revision="${draft?.revision ?? doc.revision}">
      <fieldset ${layer.locked ? 'disabled' : ''}>
        <label class="gradient-field" for="fill-kind">Type<select id="fill-kind" name="kind">
          ${Object.entries(gradientKinds).map(([value, label]) =>
            `<option value="${value}" ${value === kind ? 'selected' : ''}>${label}</option>`).join('')}</select></label>
        ${kind === 'solid'
          ? draft
            ? `<label class="gradient-field">Color<input type="text" name="solid" value="${escape(draft.solid)}" maxlength="7" autocomplete="off" spellcheck="false"></label>`
            : `${paint(layer, 'fill', 'Fill')}
              <div class="swatches">${colors.map(color => `<button type="button" data-action="fill:${color}" title="${color}"
                aria-label="Set fill ${color}" class="${layer.fill.toUpperCase() === color ? 'on' : ''}" style="--col:${color}" ${layer.locked ? 'disabled' : ''}></button>`).join('')}</div>`
          : gradientStops(gradient, layer.id) + gradientGeometryFields(gradient)}
      </fieldset>
      ${stale ? `<div class="gradient-conflict" role="status">The saved fill may have changed. Current fill: ${layer.gradient ? gradientKinds[layer.gradient.kind] : escape(layer.fill)}.
        <button type="button" data-action="gradient-review" ${layer.locked ? 'disabled' : ''}>Review latest</button></div>` : ''}
      <p class="gradient-validation" data-gradient-error role="alert" ${validation ? '' : 'hidden'}>${escape(validation)}</p>
      <div class="gradient-actions gradient-commit" ${draft ? '' : 'hidden'}>
        <button type="submit" class="cta" ${!draft || validation || layer.locked ? 'disabled' : ''}>Apply fill</button>
        <button type="button" data-action="gradient-discard">Discard</button>
      </div>
    </form>
    ${layer.kind === 'path' ? `<label class="field fill-rule">Fill rule
      <select data-key="fill_rule" ${layer.locked ? 'disabled' : ''}>
        <option value="nonzero" ${layer.fill_rule === 'evenodd' ? '' : 'selected'}>Nonzero</option>
        <option value="evenodd" ${layer.fill_rule === 'evenodd' ? 'selected' : ''}>Even–odd</option>
      </select></label>` : ''}
  </section>`
}

function beginGradientDraft(layer) {
  const existing = gradientDrafts.get(layer.id)
  if (existing) return existing
  const draft = {revision: doc.revision, kind: layer.gradient?.kind ?? 'solid', solid: layer.fill, base: layer.gradient}
  if (layer.gradient) draft.gradient = structuredClone(layer.gradient)
  gradientDrafts.set(layer.id, draft)
  return draft
}

function changeGradientKind(draft, kind) {
  if (!Object.hasOwn(gradientKinds, kind) || draft.kind === kind) return
  const old = draft.gradient
  draft.kind = kind
  if (kind === 'solid') {
    draft.solid = old?.stops[0]?.color ?? draft.solid
    return
  }
  if (old?.kind === kind) return
  const common = {}
  for (const key of ['units', 'spread', 'transform']) if (old?.[key] !== undefined) common[key] = old[key]
  const first = gradientColor.test(draft.solid) ? draft.solid : '#000000'
  const stops = old?.stops ?? [{offset: 0, color: first}, {offset: 1, color: first.toLowerCase() === '#ffffff' ? '#000000' : '#ffffff'}]
  draft.variantGeometry ??= {}
  if (old) draft.variantGeometry[old.kind] = Object.fromEntries(gradientGeometry[old.kind]
    .filter(([key]) => old[key] !== undefined).map(([key]) => [key, old[key]]))
  const previous = draft.variantGeometry[kind]
  const geometry = previous ?? Object.fromEntries(gradientGeometry[kind].filter(([, , fallback]) => fallback !== undefined)
    .map(([key,, fallback]) => [key, fallback]))
  if (!previous && old?.units === 'userSpaceOnUse') {
    if (kind === 'linear') Object.assign(geometry, {x1: old.cx - old.r, y1: old.cy, x2: old.cx + old.r, y2: old.cy})
    else Object.assign(geometry, {cx: (old.x1 + old.x2) / 2, cy: (old.y1 + old.y2) / 2, r: Math.hypot(old.x2 - old.x1, old.y2 - old.y1) / 2 || .5})
  }
  draft.gradient = {kind, ...geometry, ...common, stops}
}

function gradientFormLayer(form) {
  if (mode !== 'draw' || busy || drag || pen) return null
  const layer = displayedLayer()
  return layer?.id === form?.dataset.gradientForm && !layer.locked ? layer : null
}

function refreshGradientForm(form, draft, layer) {
  const status = gradientStatus(draft)
  const message = form.querySelector('[data-gradient-error]')
  message.textContent = status
  message.hidden = !status
  form.querySelector('.gradient-commit').hidden = !draft
  form.querySelector('[type=submit]').disabled = !draft || Boolean(status)
  const strip = form.querySelector('[data-gradient-strip]')
  if (strip && draft?.gradient) {
    strip.style.backgroundImage = gradientCss(draft.gradient)
    const option = form.querySelector('#gradient-stop option:checked')
    const selected = gradientStopOffset(draft.gradient, layer.id), stop = draft.gradient.stops[selected]
    option.textContent = `${selected + 1} · ${Number.isFinite(stop.offset) ? gradientPercent(stop.offset) + '%' : 'Invalid'}`
    const marker = form.querySelector('.gradient-stop-markers button.current')
    marker.style.setProperty('--stop-color', colorForPicker(stop.color))
    if (Number.isFinite(stop.offset)) marker.style.setProperty('--offset', gradientPercent(Math.min(1, Math.max(0, stop.offset))) + '%')
  }
  draw()
}

function rememberGradientInput(input) {
  const form = input.closest('[data-gradient-form]')
  if (!form || !input.name || input.tagName === 'SELECT') return false
  const layer = gradientFormLayer(form)
  if (!layer) return true
  const draft = beginGradientDraft(layer)
  const gradient = draft.gradient
  if (input.name === 'solid') draft.solid = input.value
  else if (input.name === 'color' || input.name === 'picker') {
    gradient.stops[gradientStopOffset(gradient, layer.id)].color = input.value
    if (input.name === 'picker') form.querySelector('#gradient-color').value = input.value
    else if (gradientColor.test(input.value)) form.querySelector('#gradient-picker').value = colorForPicker(input.value)
  } else if (input.name === 'offset' || input.name === 'stop-opacity') {
    const value = input.valueAsNumber
    gradient.stops[gradientStopOffset(gradient, layer.id)][input.name === 'offset' ? 'offset' : 'opacity'] = Number.isFinite(value) ? value / 100 : null
  } else if (gradientGeometry[gradient?.kind]?.some(([key]) => key === input.name)) {
    if ((input.name === 'fx' || input.name === 'fy') && input.value === '' && !input.validity.badInput) delete gradient[input.name]
    else gradient[input.name] = Number.isFinite(input.valueAsNumber) ? input.valueAsNumber : null
  }
  refreshGradientForm(form, draft, layer)
  return true
}

function changeGradientControl(input) {
  const form = input.closest('[data-gradient-form]')
  if (!form || (input.tagName !== 'SELECT' && input.name !== 'offset')) return false
  const layer = gradientFormLayer(form)
  if (!layer) return true
  if (input.name === 'offset') {
    const draft = gradientDrafts.get(layer.id)
    const stops = draft?.gradient.stops
    if (stops?.every(stop => Number.isFinite(stop.offset) && stop.offset >= 0 && stop.offset <= 1)) {
      const stop = stops[gradientStopOffset(draft.gradient, layer.id)]
      if (stops.some((item, index) => index > 0 && item.offset < stops[index - 1].offset)) {
        stops.sort((a, b) => a.offset - b.offset)
        draft.reordered = true
        gradientSelectedStops.set(layer.id, stops.indexOf(stop))
        panels()
        draw()
      }
    }
    return true
  }
  if (input.name === 'stop') {
    gradientSelectedStops.set(layer.id, Number(input.value))
    panels()
    return true
  }
  const draft = beginGradientDraft(layer)
  if (input.name === 'kind') changeGradientKind(draft, input.value)
  if (input.name === 'units' && gradientUnits.includes(input.value)) draft.gradient.units = input.value
  if (input.name === 'spread' && gradientSpreads.includes(input.value)) draft.gradient.spread = input.value
  panels()
  draw()
  return true
}

function addGradientStop(stops, index) {
  const left = Math.min(index, stops.length - 2), a = stops[left], b = stops[left + 1]
  const rgb = [1, 3, 5].map(i => Math.round((parseInt(colorForPicker(a.color).slice(i, i + 2), 16)
    + parseInt(colorForPicker(b.color).slice(i, i + 2), 16)) / 2).toString(16).padStart(2, '0')).join('')
  const opacity = ((a.opacity ?? 1) + (b.opacity ?? 1)) / 2
  stops.splice(left + 1, 0, {offset: (a.offset + b.offset) / 2, color: '#' + rgb, ...(opacity === 1 ? {} : {opacity})})
  return left + 1
}

function rebaseGradient(draft, layer) {
  const latest = layer.gradient, base = draft.base
  if (draft.kind === latest?.kind && draft.kind === base?.kind) {
    const current = draft.gradient
    const merged = structuredClone(latest)
    for (const key of Object.keys({...base, ...current})) {
      if (JSON.stringify(current[key]) === JSON.stringify(base[key])) continue
      if (current[key] === undefined) delete merged[key]
      else merged[key] = current[key]
    }
    const aligned = !draft.reordered && current.stops.length === base.stops.length &&
      latest.stops.length === base.stops.length && latest.stops.every((stop, i) => stop.offset === base.stops[i].offset)
    if (aligned) {
      merged.stops = latest.stops.map((stop, index) => {
        const next = {...stop}
        for (const key of ['offset', 'color', 'opacity']) {
          if (current.stops[index][key] !== base.stops[index][key]) next[key] = current.stops[index][key]
        }
        return next
      })
    }
    draft.gradient = merged
  }
  draft.base = latest
  draft.revision = doc.revision
}

function gradientAction(action, value, control) {
  const form = control.closest('[data-gradient-form]'), layer = gradientFormLayer(form)
  if (!layer) return
  if (action === 'gradient-discard') gradientDrafts.delete(layer.id)
  else if (action === 'gradient-review') {
    const existing = gradientDrafts.get(layer.id)
    if (existing) rebaseGradient(existing, layer)
  } else if (action === 'gradient-pick') gradientSelectedStops.set(layer.id, Number(value))
  else {
    const draft = beginGradientDraft(layer), gradient = draft.gradient
    const index = gradientStopOffset(gradient, layer.id)
    const stops = gradient.stops
    if (action === 'gradient-add' && stops.length < 64 && !gradientProblem(draft)) {
      gradientSelectedStops.set(layer.id, addGradientStop(stops, index))
      draft.reordered = true
    } else if (action === 'gradient-remove' && stops.length > 2) {
      stops.splice(index, 1)
      draft.reordered = true
      gradientSelectedStops.set(layer.id, Math.min(index, stops.length - 1))
    } else if (action === 'gradient-reverse' && !gradientProblem(draft)) {
      gradient.stops = stops.slice().reverse().map(stop => ({...stop, offset: 1 - stop.offset}))
      draft.reordered = true
      gradientSelectedStops.set(layer.id, stops.length - 1 - index)
    } else if (action === 'gradient-direction' && gradient.kind === 'linear') {
      Object.assign(gradient, {x1: 0, y1: 0, x2: value === 'down' ? 0 : 1, y2: value === 'right' ? 0 : 1})
    } else if (action === 'gradient-reset-transform') delete gradient.transform
  }
  panels()
  draw()
  const activeForm = $('#inspector [data-gradient-form]')
  const nextFocus = action === 'gradient-review' ? '[type=submit]:enabled'
    : action === 'gradient-discard' ? '#fill-kind'
      : ['gradient-add', 'gradient-remove', 'gradient-pick'].includes(action) ? '#gradient-stop'
        : `[data-action="${CSS.escape(control.dataset.action)}"]:enabled`
  activeForm?.querySelector(nextFocus)?.focus({preventScroll: true})
}

async function applyGradientDraft(form) {
  const layer = gradientFormLayer(form)
  const draft = layer && gradientDrafts.get(layer.id)
  if (!draft) return
  const error = gradientStatus(draft)
  if (error) { say(error); return }
  const patch = draft.kind === 'solid' ? {fill: draft.solid} : {gradient: draft.gradient}
  for (const control of form.elements) control.disabled = true
  if (await apply([{op: 'set', id: layer.id, ...patch}], draft.revision) && gradientDrafts.get(layer.id) === draft) {
    gradientDrafts.delete(layer.id)
  }
  if (mode === 'draw') {
    panels()
    draw()
    if (displayedLayer()?.id === layer.id && !gradientDrafts.has(layer.id)) $('#fill-kind')?.focus({preventScroll: true})
  }
}

const strokeDrafts = new Map()
const strokePathLengths = new Map()
const strokeCaps = ['butt', 'round', 'square']
const strokeJoins = ['miter', 'round', 'bevel']
const strokeDashTokens = /^[+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?$/
const strokeDashPreviewBudget = 131_072
const strokeDefaults = {cap: 'butt', join: 'miter', miter_limit: 4, dashes: [], dash_offset: 0}

function strokeStyleFields(layer) {
  const style = {...strokeDefaults, ...layer.stroke_style}
  return {...style, dashes: style.dashes.join(', '), miter_limit: String(style.miter_limit), dash_offset: String(style.dash_offset)}
}

function strokeStyleValue(fields) {
  const text = fields.dashes.trim()
  const tokens = text ? text.split(/\s*,\s*|\s+/) : []
  const pattern = tokens.map(Number)
  if (tokens.some(token => !strokeDashTokens.test(token)) || pattern.some(value =>
    !Number.isFinite(value) || value < 0 || value > 0 && (!Number.isFinite(Math.fround(value)) || Math.fround(value) === 0))) {
    return {error: 'Use comma- or space-separated nonnegative dash lengths.'}
  }
  if (pattern.length * (pattern.length % 2 ? 2 : 1) > 64) return {error: 'A pattern can contain up to 64 lengths after an odd list repeats.'}
  if (pattern.length && pattern.every(value => value === 0)) return {error: 'At least one dash length must be positive.'}
  const rasterPattern = pattern.length % 2 ? [...pattern, ...pattern] : pattern
  if (!Number.isFinite(rasterPattern.reduce((sum, value) => Math.fround(sum + Math.fround(value)), 0))) {
    return {error: 'The combined dash lengths exceed raster precision.'}
  }
  const miter = Number(fields.miter_limit), offset = Number(fields.dash_offset)
  if (!fields.miter_limit || !Number.isFinite(miter) || miter < 1) return {error: 'Miter limit must be 1 or greater.'}
  if (!fields.dash_offset || !Number.isFinite(offset)) return {error: 'Enter a finite dash offset.'}
  const style = {}
  if (fields.cap !== 'butt') style.cap = fields.cap
  if (fields.join !== 'miter') style.join = fields.join
  if (miter !== 4) style.miter_limit = miter
  if (pattern.length) style.dashes = pattern
  if (offset !== 0) style.dash_offset = offset
  return {style}
}

function strokePathMeasure(layer) {
  if (layer.kind !== 'path') return {length: 2 * (layer.width + layer.height), contours: 1}
  const cached = strokePathLengths.get(layer.id)
  if (cached?.d === layer.d) return cached
  if (layer.typography) {
    const outline = svgEl('path', {d: layer.d})
    const measure = {d: layer.d, length: outline.getTotalLength(), contours: (layer.d.match(/M/g) || []).length}
    strokePathLengths.set(layer.id, measure)
    return measure
  }
  let previous, start, length = 0, contours = 0
  for (const {command, points} of segmentsOf(layer.d)) {
    if (command === 'M') {
      contours++
      previous = start = points[0]
      continue
    }
    for (const point of command === 'Z' ? [start] : points) {
      length += Math.hypot(point[0] - previous[0], point[1] - previous[1])
      previous = point
    }
  }
  const measure = {d: layer.d, length, contours}
  strokePathLengths.set(layer.id, measure)
  return measure
}

function strokeDashCost(style, measure) {
  const pattern = style?.dashes
  if (!pattern?.length) return 0
  const repeat = pattern.length % 2 ? 2 : 1
  const period = repeat * pattern.reduce((sum, value) => sum + value, 0)
  if (!Number.isFinite(period) || period <= 0) return Infinity
  return (Math.ceil(measure.length / period) + measure.contours) * pattern.length * repeat
}

const strokeSwatchMeasure = {length: 120, contours: 1}

function strokeSvgStyle(style, measure, budget = {remaining: strokeDashPreviewBudget}) {
  if (!style) return {}
  const attrs = {
    'stroke-linecap': style.cap ?? 'butt',
    'stroke-linejoin': style.join ?? 'miter',
    'stroke-miterlimit': style.miter_limit ?? 4,
  }
  const cost = strokeDashCost(style, measure)
  if (cost > 0 && cost <= budget.remaining) {
    budget.remaining -= cost
    const pattern = style.dashes
    const period = pattern.reduce((sum, value) => sum + value, 0) * (pattern.length % 2 ? 2 : 1)
    attrs['stroke-dasharray'] = pattern.join(' ')
    if (style.dash_offset) attrs['stroke-dashoffset'] = Math.abs(style.dash_offset) / period > 65536
      ? style.dash_offset % period : style.dash_offset
  }
  return attrs
}

function strokePreviewIsDense(style, layer) {
  return Boolean(style?.dashes?.length && (strokeDashCost(style, strokePathMeasure(layer)) > strokeDashPreviewBudget ||
    strokeDashCost(style, strokeSwatchMeasure) > strokeDashPreviewBudget))
}

function strokeSample(style) {
  const attributes = strokeSvgStyle(style, strokeSwatchMeasure)
  // Give the sample an explicit solid pattern when a draft is too dense or is reset.
  return {...attributes, 'stroke-dasharray': attributes['stroke-dasharray'] ?? 'none',
    'stroke-dashoffset': attributes['stroke-dashoffset'] ?? 0,
    'stroke-linecap': attributes['stroke-linecap'] ?? 'butt',
    'stroke-linejoin': attributes['stroke-linejoin'] ?? 'miter',
    'stroke-miterlimit': attributes['stroke-miterlimit'] ?? 4}
}

function strokeStyleForm(layer) {
  const draft = strokeDrafts.get(layer.id)
  const fields = {...strokeStyleFields(layer), ...draft?.fields}
  const stale = draft && draft.revision !== doc.revision
  const {style, error} = strokeStyleValue(fields)
  const dense = strokePreviewIsDense(style, layer)
  const select = (key, label, choices) => `<label class="stroke-field">${label}<select name="${key}">
    ${choices.map(value => `<option value="${value}" ${fields[key] === value ? 'selected' : ''}>${value[0].toUpperCase() + value.slice(1)}</option>`).join('')}
  </select></label>`
  const number = (key, label, bound = '') => `<label>${label}<input name="${key}" required type="number"
    step="any" ${bound} value="${escape(fields[key])}"></label>`
  const sample = Object.entries(strokeSample(style)).map(([key,value]) => `${key}="${value}"`).join(' ')
  return `<details class="stroke-controls" ${draft || layer.stroke_style ? 'open' : ''}>
    <summary>Stroke style</summary>
    <form data-stroke-style="${layer.id}" data-revision="${draft?.revision ?? doc.revision}">
      <fieldset ${layer.locked ? 'disabled' : ''}>
        <svg class="stroke-sample" aria-hidden="true" viewBox="0 0 120 32" preserveAspectRatio="xMidYMid meet">
          <path data-stroke-sample fill="none" stroke="currentColor" stroke-width="3" d="M10 24 H51 L67 8 H110" ${sample}/>
        </svg>
        ${select('cap', 'Cap', strokeCaps)}
        ${select('join', 'Join', strokeJoins)}
        <div class="stroke-numbers">
          ${number('miter_limit', 'Miter limit', 'min="1"')}
          ${number('dash_offset', 'Dash offset')}
        </div>
        <label class="stroke-pattern">Dash lengths<input name="dashes" type="text" value="${escape(fields.dashes)}"
          maxlength="2048" placeholder="Solid" spellcheck="false" autocomplete="off" aria-describedby="stroke-pattern-hint"></label>
        <small id="stroke-pattern-hint" class="muted">Separate lengths with spaces or commas.</small>
        <div class="stroke-actions" role="group" aria-label="Dash presets">
          <button type="button" data-action="stroke-preset:solid">Solid</button>
          <button type="button" data-action="stroke-preset:dashed">Dashed</button>
          <button type="button" data-action="stroke-preset:dotted">Dotted</button>
        </div>
      </fieldset>
      ${stale ? `<div class="stroke-conflict" role="status">
        The project changed while you were editing. Review to keep your edits and the latest values for untouched fields.
        <button type="button" data-action="stroke-review" ${layer.locked ? 'disabled' : ''}>Review latest</button>
      </div>` : ''}
      <p class="stroke-validation" data-stroke-error role="alert" ${error ? '' : 'hidden'}>${error ?? ''}</p>
      <p class="muted stroke-density" data-stroke-density role="status" ${dense ? '' : 'hidden'}>Dense dashes display as solid in the preview.</p>
      <div class="stroke-actions stroke-commit">
        <button type="submit" class="cta" ${!draft || stale || error || layer.locked ? 'disabled' : ''}>Apply style</button>
        <button type="button" data-action="stroke-discard" ${draft ? '' : 'hidden'}>Discard</button>
        <button type="button" data-action="stroke-reset" ${layer.locked || !layer.stroke_style && !draft ? 'disabled' : ''}>Reset style</button>
      </div>
    </form>
  </details>`
}

function strokeEditorLayer(form) {
  if (mode !== 'draw' || busy || drag || pen) return null
  const layer = displayedLayer()
  return layer?.id === form?.dataset.strokeStyle && !layer.locked && layer.kind !== 'raster' ? layer : null
}

function beginStrokeDraft(layer) {
  let draft = strokeDrafts.get(layer.id)
  if (!draft) {
    draft = {revision: doc.revision, fields: {}}
    strokeDrafts.set(layer.id, draft)
  }
  return draft
}

function syncStrokeEditor(form, layer) {
  const draft = strokeDrafts.get(layer.id)
  const {style, error} = strokeStyleValue({...strokeStyleFields(layer), ...draft?.fields})
  const message = form.querySelector('[data-stroke-error]')
  message.textContent = error ?? ''
  message.hidden = !error
  form.querySelector('[data-stroke-density]').hidden = !strokePreviewIsDense(style, layer)
  form.querySelector('[data-action="stroke-discard"]').hidden = !draft
  form.querySelector('[data-action="stroke-reset"]').disabled = !layer.stroke_style && !draft
  form.querySelector('[type=submit]').disabled = !draft || draft.revision !== doc.revision || Boolean(error)
  const sample = form.querySelector('[data-stroke-sample]')
  for (const [key,value] of Object.entries(strokeSample(style))) sample.setAttribute(key, value)
  draw()
}

function rememberStrokeInput(input) {
  const form = input.closest('[data-stroke-style]')
  if (!form || !input.name) return false
  const layer = strokeEditorLayer(form)
  if (!layer) return true
  const saved = strokeStyleFields(layer)
  if (!Object.hasOwn(saved, input.name)) return true
  const draft = beginStrokeDraft(layer)
  if (draft.revision === doc.revision && input.value === saved[input.name]) delete draft.fields[input.name]
  else draft.fields[input.name] = input.value
  if (!Object.keys(draft.fields).length) strokeDrafts.delete(layer.id)
  syncStrokeEditor(form, layer)
  return true
}

function strokeAction(action, value, control) {
  const form = control.closest('[data-stroke-style]'), layer = strokeEditorLayer(form)
  if (!layer) {
    if (form && action === 'stroke-discard' && !busy && strokeDrafts.delete(form.dataset.strokeStyle)) {
      panels()
      draw()
    }
    return
  }
  const id = layer.id
  if (action === 'stroke-discard') strokeDrafts.delete(id)
  else if (action === 'stroke-review') {
    const draft = strokeDrafts.get(id)
    if (draft) draft.revision = doc.revision
  } else if (action === 'stroke-reset') {
    beginStrokeDraft(layer).fields = strokeStyleFields({})
  } else if (action === 'stroke-preset') {
    const draft = beginStrokeDraft(layer), width = layer.stroke_width
    if (value === 'solid') Object.assign(draft.fields, {dashes: '', dash_offset: '0'})
    if (value === 'dashed') Object.assign(draft.fields, {dashes: [3 * width, 2 * width].join(', '), dash_offset: '0'})
    if (value === 'dotted') Object.assign(draft.fields, {cap: 'round', dashes: [0, 2 * width].join(', '), dash_offset: '0'})
  }
  panels()
  draw()
  const next = $('#inspector [data-stroke-style]')
  if (action === 'stroke-review') next?.querySelector('[type=submit]:enabled')?.focus({preventScroll: true})
  else if (action === 'stroke-discard') next?.querySelector('[name=cap]')?.focus({preventScroll: true})
  else next?.querySelector(`[data-action="${CSS.escape(control.dataset.action)}"]`)?.focus({preventScroll: true})
}

async function applyStrokeStyle(form) {
  const layer = strokeEditorLayer(form)
  const draft = layer && strokeDrafts.get(layer.id)
  if (!draft) return
  if (draft.revision !== doc.revision) { say('Review the latest stroke style before applying edits.'); return }
  const {style, error} = strokeStyleValue({...strokeStyleFields(layer), ...draft.fields})
  if (error) { say(error); return }
  for (const control of form.elements) control.disabled = true
  if (await apply([{op: 'set', id: layer.id, stroke_style: style}], draft.revision) && strokeDrafts.get(layer.id) === draft) {
    strokeDrafts.delete(layer.id)
  }
  if (mode === 'draw') { panels(); draw() }
}

const supportsType = () => mode === 'draw' || mode === 'canvas'
const typeLimits = {size: [.1, 1296], tracking: [-500, 5000], leading: [.5, 10]}
const typeDefaults = {text: '', size: 32, align: 'left', tracking: 0, leading: 1.2, font: ''}
const typeMaxFontBytes = 4 * 1024 * 1024
const ordinaryTypePath = layer => layer?.kind === 'path' && !layer.typography
const typePanelLayer = layer => layer?.typography || ordinaryTypePath(layer)
const defaultTypeBaseline = {start: 0, end: 1, offset: 0}
const typePathFields = ['start', 'end', 'offset']
const baselineFieldValue = (baseline, key) => key === 'offset' ? baseline.offset : Number((baseline[key] * 100).toPrecision(15))
let typeDraft, typeOutlineTarget, typeWorking = false, typeOpener, typeGuideCache

function typeDialogs() {
  return `<dialog id="type-editor" aria-labelledby="type-heading">
    <form id="type-form" novalidate>
      <div class="between"><h2 id="type-heading">Add text</h2><button type="button" class="icon" data-action="type-cancel"
        aria-label="Close text editor">${icon('x')}</button></div>
      <p id="type-path-notice" class="muted" hidden></p>
      <label class="type-label" for="type-content">Text</label>
      <textarea id="type-content" name="text" rows="4" autofocus placeholder="Type your text"></textarea>
      <div class="type-fields">
        <label for="type-font">Font</label><select id="type-font" name="font"></select>
        <label id="type-file-label" for="type-font-file">Font file</label>
        <input id="type-font-file" type="file" name="font_file" accept=".ttf,.otf,font/ttf,font/otf">
        <label for="type-size">Size (px)</label>
        <input id="type-size" type="number" name="size" min=".1" max="1296" step="any" value="32">
        <label for="type-align">Alignment</label>
        <select id="type-align" name="align"><option value="left">Left</option><option value="center">Center</option><option value="right">Right</option></select>
        <label for="type-tracking">Tracking (1/1000 em)</label>
        <input id="type-tracking" type="number" name="tracking" min="-500" max="5000" step="any" value="0">
        <label id="type-leading-label" for="type-leading">Line height (× size)</label>
        <input id="type-leading" type="number" name="leading" min=".5" max="10" step="any" value="1.2">
      </div>
      <fieldset id="type-path-fields" class="type-fields" hidden disabled>
        <legend>Baseline</legend>
        <label for="type-start">Start (%)</label>
        <input id="type-start" type="number" name="start" min="0" max="100" step="any" value="0">
        <label for="type-end">End (%)</label>
        <input id="type-end" type="number" name="end" min="0" max="100" step="any" value="100">
        <label for="type-offset">Offset (px)</label>
        <input id="type-offset" type="number" name="offset" step="any" value="0" aria-describedby="type-path-offset-note">
        <p id="type-path-offset-note" class="muted">Percentages follow the path direction. Positive offset moves text down on a left-to-right horizontal path.</p>
      </fieldset>
      <details id="type-baseline-details" hidden>
        <summary>Advanced baseline</summary>
        <label for="type-baseline">SVG path data</label>
        <textarea id="type-baseline" name="baseline" rows="3" spellcheck="false" autocapitalize="off" aria-describedby="type-baseline-help"></textarea>
        <p id="type-baseline-help" class="muted">Use one open or closed contour.</p>
      </details>
      <p id="type-font-help" class="muted">Use static TrueType outlines (.ttf or .otf), up to 4 MiB. CFF outlines and variable fonts are unsupported. Choose a font you have permission to embed.</p>
      <p id="type-conflict" class="muted" role="status" hidden></p>
      <p id="type-saved" hidden></p>
      <p id="type-error" role="alert" hidden></p>
      <div class="type-actions">
        <button id="type-save" class="cta" type="submit">Add text</button>
        <button type="button" id="type-review" data-action="type-review" hidden>Review current project</button>
        <button type="button" data-action="type-cancel">Cancel</button>
      </div>
    </form>
  </dialog>
  <dialog id="type-outline" aria-labelledby="type-outline-heading">
    <form id="type-outline-form">
      <h2 id="type-outline-heading">Outline text?</h2>
      <p>Converts this text to editable vector paths. To change the words or font again, undo the conversion.</p>
      <p id="type-outline-error" role="alert" hidden></p>
      <div class="type-actions"><button class="cta" type="submit">Convert to paths</button>
        <button type="button" data-action="type-cancel-outline">Cancel</button></div>
    </form>
  </dialog>`
}

function ordinaryPathTypeInspector(layer) {
  return `<section class="block type-inspector" aria-label="Type on path">
    <h3>Type on path</h3>
    <button type="button" class="cta" data-action="type-on-path" ${lockedNodes.has(layer.id) ? 'disabled' : ''}>Type on path…</button>
    <p class="muted">${lockedNodes.has(layer.id) ? 'Unlock this path to add text.' : 'Replace this path with editable text that follows its shape. Undo restores the path.'}</p>
  </section>`
}

function typeInspector(layer) {
  const type = layer.typography
  const locked = lockedNodes.has(layer.id)
  const family = [type.family, type.style].filter(Boolean).join(' · ')
  const snippet = Array.from(type.text).slice(0, 180).join('')
  const path = type.baseline
  return `<section class="block type-inspector" aria-label="Editable text">
    <h3>${path ? 'Text on path' : 'Text'}</h3>
    <p class="type-sample">${escape(snippet)}${snippet.length < type.text.length ? '…' : ''}</p>
    <p class="muted" title="${escape(family)}">${escape(family)} · ${type.size} px</p>
    ${path ? `<p class="muted">${baselineFieldValue(path, 'start')}%–${baselineFieldValue(path, 'end')}% of baseline</p>` : ''}
    ${path && type.overflow ? `<p class="type-overflow" role="status">${type.empty ? 'No glyphs fit on the available path.'
      : 'Text extends beyond the available path.'} The complete text is saved.</p>` : ''}
    <div class="type-actions">
      <button type="button" class="cta" data-action="type-edit" ${locked ? 'disabled' : ''}>Edit text…</button>
      <button type="button" data-action="type-outline" ${locked ? 'disabled' : ''}>Outline…</button>
    </div>
    ${locked ? '<p class="muted">Unlock this layer to edit or outline its text.</p>' : ''}
  </section>`
}

function typeAvailableFonts() {
  const fonts = new Map()
  for (const layer of doc.layers) {
    const type = layer.typography
    if (!type || !/^[a-f0-9]{64}$/.test(type.font)) continue
    fonts.set(type.font, [type.family, type.style].filter(Boolean).join(' · ') || 'Embedded font')
  }
  return [...fonts].sort((a, b) => a[1].localeCompare(b[1]))
}

function syncTypeDialog() {
  if (!typeDraft || !$('#type-editor').open) return
  const fields = $('#type-form').elements, draft = typeDraft
  const fonts = [['', 'Choose a local font…'], ...typeAvailableFonts()]
  const previous = fields.font.options.length ? fields.font.value : draft.base.font
  if (previous && !fonts.some(([id]) => id === previous)) fonts.push([previous, 'Font no longer available'])
  if (fields.font.options.length !== fonts.length || fonts.some(([key, name], index) =>
    fields.font.options[index].value !== key || fields.font.options[index].text !== name)) {
    fields.font.replaceChildren(...fonts.map(([key, label]) => new Option(label, key)))
    fields.font.value = previous
  }
  const local = fields.font.value === ''
  $('#type-file-label').hidden = fields.font_file.hidden = !local
  $('#type-font-help').hidden = !local
  const latest = draft.id && layers.get(draft.id)
  const missing = draft.id && (draft.converting ? !ordinaryTypePath(latest) : !latest?.typography)
  const locked = draft.id && lockedNodes.has(draft.id)
  const stale = draft.revision !== doc.revision
  const message = missing ? 'This layer changed or was removed. Cancel to return to the artwork.'
    : locked ? 'This layer is locked. Unlock it before saving.'
      : stale ? (draft.converting ? 'The project changed. Review to use the path’s current shape.'
        : 'The project changed. Review the current text before saving your changes.') : ''
  $('#type-conflict').textContent = message
  $('#type-conflict').hidden = !message
  const saved = $('#type-saved')
  saved.hidden = !stale || !latest?.typography
  if (!saved.hidden) saved.textContent = 'Saved text\n' + latest.typography.text
  $('#type-review').hidden = !stale || missing || locked || typeWorking
  $('#type-save').disabled = Boolean(message) || typeWorking
  for (const input of fields) if (input.matches('input, textarea, select')) input.disabled = typeWorking
}

function openTypeEditor(point, layer, opener = document.activeElement, converting = false) {
  if (!supportsType() || busy || drag || typeWorking || layer && lockedNodes.has(layer.id)) return
  const dialog = $('#type-editor'), form = $('#type-form')
  if (dialog.open) return
  if (converting && !ordinaryTypePath(layer)) return
  const base = layer?.typography ? {...layer.typography} : {...typeDefaults}
  if (converting) base.baseline = {...defaultTypeBaseline, d: layer.d}
  const path = Boolean(base.baseline)
  typeDraft = {base, revision: doc.revision, id: layer?.id, point, converting}
  typeOpener = opener
  form.reset()
  for (const key of Object.keys(typeDefaults)) {
    if (key !== 'font') form.elements[key].value = base[key]
  }
  form.elements.font.replaceChildren()
  form.elements.text.rows = path ? 2 : 4
  dialog.dataset.placement = path ? 'path' : 'point'
  form.elements.align.options[0].text = path ? 'Start of interval' : 'Left'
  form.elements.align.options[2].text = path ? 'End of interval' : 'Right'
  $('#type-leading-label').hidden = form.elements.leading.hidden = path
  $('#type-path-fields').hidden = $('#type-path-fields').disabled = !path
  const details = $('#type-baseline-details')
  details.hidden = !path || converting
  details.open = false
  if (path) {
    for (const key of typePathFields) form.elements[key].value = baselineFieldValue(base.baseline, key)
    form.elements.baseline.value = base.baseline.d
  }
  const notice = $('#type-path-notice')
  notice.hidden = !path
  notice.textContent = converting ? 'This replaces the original path with editable text. Undo restores the path. Enter one line of text.'
    : 'Enter one line of text. Set where it falls along the baseline.'
  $('#type-heading').textContent = converting ? 'Type on path' : layer ? (path ? 'Edit text on path' : 'Edit text') : 'Add text'
  $('#type-save').textContent = converting ? 'Replace path' : layer ? 'Save text' : 'Add text'
  $('#type-error').hidden = true
  dialog.showModal()
  syncTypeDialog()
}

function showTypeError(message) {
  const note = $('#type-error')
  note.textContent = message
  note.hidden = !message
}

function reviewTypeDraft() {
  if (!typeDraft || !$('#type-editor').open || typeWorking) return
  const form = $('#type-form'), fields = form.elements
  const {id, base, converting} = typeDraft
  const layer = id && layers.get(id), latest = layer?.typography
  if (id && (lockedNodes.has(id) || (converting ? !ordinaryTypePath(layer) : !latest))) return
  if (converting) base.baseline.d = layer.d
  if (latest) {
    for (const key of Object.keys(typeDefaults)) {
      if (fields[key].value === String(base[key]) && (key !== 'font' || !fields.font_file.files.length)) {
        if (key === 'font' && ![...fields.font.options].some(option => option.value === latest.font)) {
          fields.font.add(new Option([latest.family, latest.style].filter(Boolean).join(' · '), latest.font))
        }
        fields[key].value = latest[key]
      }
    }
    if (base.baseline && latest.baseline) {
      for (const key of typePathFields) {
        if (fields[key].valueAsNumber === baselineFieldValue(base.baseline, key)) {
          fields[key].value = baselineFieldValue(latest.baseline, key)
        }
      }
      if (fields.baseline.value === base.baseline.d) fields.baseline.value = latest.baseline.d
    }
    typeDraft.base = {...latest}
  }
  typeDraft.revision = doc.revision
  showTypeError('')
  syncTypeDialog()
  $('#type-save').focus()
}

async function embeddedFontData(file) {
  const bytes = new Uint8Array(await file.arrayBuffer())
  const chunks = []
  for (let start = 0; start < bytes.length; start += 8192) chunks.push(String.fromCharCode(...bytes.subarray(start, start + 8192)))
  return btoa(chunks.join(''))
}

async function saveTypography(event) {
  event.preventDefault()
  if (!typeDraft || typeWorking || busy || drag || !supportsType()) return
  syncTypeDialog()
  if ($('#type-save').disabled) return
  const form = event.currentTarget, fields = form.elements, draft = typeDraft
  const text = fields.text.value, path = Boolean(draft.base.baseline)
  if (path && text.includes('\n')) { showTypeError('Text on a path supports one line. Remove line breaks.'); fields.text.focus(); return }
  if (!text.trim()) { showTypeError('Enter text that contains a visible character.'); fields.text.focus(); return }
  if ([...text].length > 1024 || text.split('\n').length > 64) {
    showTypeError('Text can contain up to 1,024 characters across 64 lines.')
    fields.text.focus()
    return
  }
  const values = {text, align: fields.align.value}
  for (const [key, [min, max]] of Object.entries(typeLimits)) {
    if (path && key === 'leading') continue
    const value = fields[key].valueAsNumber
    if (!Number.isFinite(value) || value < min || value > max) {
      showTypeError(`Enter a ${key} from ${min} to ${max}.`)
      fields[key].focus()
      return
    }
    values[key] = value
  }
  if (path) {
    const initial = draft.base.baseline
    const start = fields.start.valueAsNumber, end = fields.end.valueAsNumber, offset = fields.offset.valueAsNumber
    if (!Number.isFinite(start) || !Number.isFinite(end) || start < 0 || end > 100 || start >= end) {
      showTypeError('Choose start and end percentages from 0 to 100, with start before end.')
      fields.start.focus()
      return
    }
    if (!Number.isFinite(offset)) { showTypeError('Enter a finite baseline offset.'); fields.offset.focus(); return }
    if (draft.converting) Object.assign(values, {start: start / 100, end: end / 100, offset})
    else {
      const d = fields.baseline.value.trim()
      if (!d) {
        showTypeError('Enter SVG path data for the baseline.')
        $('#type-baseline-details').open = true
        fields.baseline.focus()
        return
      }
      if (d !== initial.d || start !== baselineFieldValue(initial, 'start') ||
          end !== baselineFieldValue(initial, 'end') || offset !== initial.offset) {
        values.baseline = {
          d,
          start: start === baselineFieldValue(initial, 'start') ? initial.start : start / 100,
          end: end === baselineFieldValue(initial, 'end') ? initial.end : end / 100,
          offset,
        }
      }
    }
  }
  const font = fields.font.value, file = fields.font_file.files[0]
  if (font ? !typeAvailableFonts().some(([id]) => id === font)
    : !file?.size || file.size > typeMaxFontBytes || !/\.(ttf|otf)$/i.test(file.name)) {
    showTypeError(font ? 'Choose a font still embedded in this project.' : 'Choose a static TrueType font file of at most 4 MiB.')
    const input = font ? fields.font : fields.font_file
    input.focus()
    return
  }
  typeWorking = true
  syncTypeDialog()
  showTypeError('')
  try {
    if (font) values.font = font
    else values.font_data = await embeddedFontData(file)
    if (draft.revision !== doc.revision) return
    const id = draft.id ?? uniqueLayerId('text')
    const fields = Object.fromEntries(Object.entries(values).filter(([key, value]) => value !== draft.base[key]))
    if (draft.id && !draft.converting && !Object.keys(fields).length) {
      $('#type-editor').close()
      return
    }
    const change = draft.converting ? {op: 'text_on_path', id, ...values}
      : draft.id ? {op: 'set_text', id, ...fields} : {op: 'add_text', id, ...draft.point, ...values}
    const changes = draft.id ? [change] : [change, {op: 'select', id}]
    if (await apply(changes, draft.revision, showTypeError)) {
      $('#type-editor').close()
      focusedGroup = null
      grouping = false
      groupPicks.clear()
      tab = mode === 'canvas' ? 'type' : 'design'
      if (!draft.id) setTool(mode === 'canvas' ? 'hand' : 'select')
      panels()
      $('#inspector').classList.add('show')
      $('#inspector [data-action="type-edit"]')?.focus({preventScroll: true})
    }
  } catch (error) {
    showTypeError(error.message || 'The font file could not be read.')
  } finally {
    typeWorking = false
    syncTypeDialog()
  }
}

function openTypeOutline(layer, opener) {
  if (!supportsType() || busy || drag || !layer?.typography || lockedNodes.has(layer.id)) return
  typeOpener = opener
  typeOutlineTarget = {id: layer.id, revision: doc.revision}
  $('#type-outline-error').hidden = true
  $('#type-outline').showModal()
}

function setupType() {
  for (const dialog of [$('#type-editor'), $('#type-outline')]) {
    dialog.addEventListener('cancel', event => { if (typeWorking) event.preventDefault() })
    dialog.addEventListener('close', () => {
      if (dialog.id === 'type-editor') typeDraft = null
      else typeOutlineTarget = null
      if (typeOpener?.isConnected && !$('#inspector').contains(document.activeElement)) typeOpener.focus({preventScroll: true})
    })
  }
  $('#type-font').addEventListener('change', () => { showTypeError(''); syncTypeDialog() })
  const form = $('#type-form')
  form.addEventListener('submit', saveTypography)
  form.addEventListener('keydown', event => {
    if (event.key !== 'Enter' || !(event.ctrlKey || event.metaKey) || event.isComposing) return
    event.preventDefault()
    if (!$('#type-save').disabled) form.requestSubmit()
  })
  $('#type-outline-form').addEventListener('submit', async event => {
    event.preventDefault()
    if (typeWorking || busy || drag || !typeOutlineTarget || !supportsType()) return
    const {id, revision} = typeOutlineTarget
    const error = message => { const node = $('#type-outline-error'); node.textContent = message; node.hidden = false }
    if (revision !== doc.revision) { error('The project changed. Reopen Outline to review the current text.'); return }
    if (!layers.get(id)?.typography || lockedNodes.has(id)) return
    typeWorking = true
    event.submitter.disabled = true
    try {
      if (await apply([{op: 'outline_text', id}], revision, error)) $('#type-outline').close()
    } finally {
      typeWorking = false
      event.submitter.disabled = false
    }
  })
}

function properties(layer) {
  if (!layer) return '<div class="block muted">Select a layer to edit its properties.</div>'
  const raster = layer.kind === 'raster'
  return `<div class="block obj line"><div class="thumb">${icon(glyph(layer))}</div><div><strong>${escape(title(layer))}</strong><small>${raster ? 'Image · ' + layer.raster.width + ' × ' + layer.raster.height : layer.typography ? 'Editable text' : layer.kind}</small></div><span class="spacer"></span>
    ${toggle(layer, 'locked')}${toggle(layer, 'visible')}</div>
    ${mode === 'draw' && doc.timeline ? `<div class="block"><button type="button" id="draw-open-motion-path" data-action="open-motion-path">${icon('spline')}Edit motion path in Video</button></div>` : ''}
    ${mode === 'draw' && videoHintSpan(layer) ? `<div class="block"><button type="button" class="draw-shape-hints"
      id="draw-open-shape-hints" data-action="open-shape-hints">${icon('spline')}Edit shape hints in Video</button></div>` : ''}
    ${mode === 'draw' && typePanelLayer(layer) ? (layer.typography ? typeInspector(layer) : ordinaryPathTypeInspector(layer)) : ''}
    ${mode === 'photo' && raster ? photoMaskInspector(layer) : ''}
    ${nodeAppearance(layer)}
    ${mode === 'photo' && raster ? rasterAdjustments(layer) : ''}
    ${parents.has(layer.id) ? `<div class="block relationship"><button type="button" data-action="focus-group:${parents.get(layer.id)}">Open parent group</button>
      ${groups.get(parents.get(layer.id))?.clip === layer.id ? '<small>Mask outline shown on the artboard.</small>' : ''}</div>` : ''}
    ${raster || mode === 'photo' ? '' : fillEditor(layer)}
    <div class="block"><h3>Geometry</h3>
    <div class="pair">${field(layer, 'x', 'X')}${field(layer, 'y', 'Y')}</div>
    <div class="pair">${field(layer, 'width', 'W', 'min="0.001"')}${field(layer, 'height', 'H', 'min="0.001"')}</div></div>
    ${affineEditor(layer)}
    ${raster || layer.stroke === undefined ? '' : `<div class="block"><h3>Stroke</h3>${paintTokenTag(layer,'stroke')}${paint(layer, 'stroke', 'Stroke')}
    <div class="pair">${field(layer, 'stroke_width', 'Width', 'min="0.001"')}</div>
    ${mode === 'draw' ? strokeStyleForm(layer) : ''}</div>`}`
}

function syncWorkspace() {
  const name = workspaceTitle()
  $('#editor').dataset.workspace = mode
  $('#workspace-name').textContent = name
  $('.bar .brand').setAttribute('aria-label', `Liris ${name} workspaces`)
  for (const item of document.querySelectorAll('#workspaces li[data-workspace]')) {
    const current = item.dataset.workspace === mode
    item.toggleAttribute('data-current', current)
    const control = item.querySelector('button')
    if (current) control.setAttribute('aria-current', 'page')
    else control.removeAttribute('aria-current')
    item.querySelector('.workspace-status').textContent = current ? 'Current' : 'Open'
  }
  const audio = mode === 'audio', video = mode === 'video', docs = mode === 'docs', sculpt = mode === 'sculpt'
  $('#layers').setAttribute('aria-label', mode === 'canvas' ? 'Artboards' : audio ? 'Audio clips' : docs ? 'Document outline' : sculpt ? 'Mesh geometry' : 'Layers')
  $('#audio-stage').hidden = !audio
  $('#audio-bounce').hidden = !audio
  $('#docs-stage').hidden = !docs
  syncSheetsWorkspace()
  $('#sculpt-stage').hidden = $('#sculpt-exports').hidden = !sculpt
  $('#stage').hidden = audio || docs || sculpt
  $('#artwork-zoom').hidden = audio || docs || sculpt
  $('#video-transport').hidden = !video
  $('#video-export').hidden = !video
  const photo = mode === 'photo', imageExport = $('#png-settings')
  imageExport.hidden = video || audio || docs || sculpt
  imageExport.setAttribute('popovertarget', photo ? 'photo-export-menu' : 'png-export')
  imageExport.setAttribute('aria-label', photo ? 'Export image' : 'Image export settings')
  imageExport.title = photo ? 'Export PNG, JPEG, ORA or SVG' : 'Export PNG or JPEG'
  imageExport.classList.toggle('photo-export-primary', photo)
  imageExport.innerHTML = photo ? icon('download') + 'Export image' : icon('chevron-down')
  $('.export-actions > [data-board-export]').hidden = photo || video || audio || docs || sculpt
  $('#project-menu [data-action="place-png"]').hidden = video || audio || docs || sculpt
  document.title = `Liris ${name} · ${project.name}`
  $('#sheet').dataset.tool = tool
  $('.tools').innerHTML = toolbar()
  $('.tools').setAttribute('aria-label', video ? 'Video preview tools' : photo ? 'Photo tools' : 'Canvas tools')
  updatePhotoBrushUI()
}

function boardList(board) {
  return `<div class="panelhead"><h3>Artboards</h3>${button('add-board', 'plus', 'Add artboard')}</div>
    <div class="board-list">${artboards().map(item => `<button type="button" data-action="select-board:${item.id}"
      class="board-row" ${item.id === board.id ? 'aria-current="true"' : ''}>
      ${icon('frame')}<span class="board-row-info"><strong>${escape(item.name)}</strong>
      <small title="${item.width} × ${item.height}">${artboardSizeText(item.width, item.height)}</small></span>${item.locked ? icon('lock') : ''}</button>`).join('')}</div>`
}

const savedFitSelection = () => layers.get(doc.selection) || groups.get(doc.selection)
const hasVisibleArtwork = () => doc.layers.some(layer => {
  if (!layer.visible) return false
  for (let parent = parents.get(layer.id); parent; parent = parents.get(parent)) {
    if (groups.get(parent).visible === false) return false
  }
  return true
})

function boardFitTools(board, dirty) {
  const selection = savedFitSelection()
  const visible = hasVisibleArtwork()
  return `<section class="block board-fit" aria-label="Fit artboard">
    <h3>Fit frame</h3>
    <fieldset ${board.locked || dirty ? 'disabled' : ''}>
      <button type="button" data-action="fit-board:artwork" aria-describedby="fit-visible" ${visible ? '' : 'disabled'}>
        ${icon('maximize')}Fit to artwork
      </button>
      <p class="muted" id="fit-visible">${visible ? 'Uses overlapping painted artwork. Hidden layers are excluded.' : 'No visible artwork to fit.'}</p>
      <button type="button" data-action="fit-board:selection" aria-describedby="fit-selection" ${selection ? '' : 'disabled'}>
        ${icon('scan')}Fit to selection
      </button>
      <p class="muted" id="fit-selection">${selection
        ? `Saved selection: <strong>${escape(nodeTitle(selection))}</strong> · ${groups.has(selection.id) ? 'Group' : 'Layer'}`
        : 'Select a layer in Draw or Photo first.'}</p>
    </fieldset>
    <p class="muted" data-fit-draft role="status" ${dirty ? '' : 'hidden'}>Apply or discard the frame edits before fitting.</p>
  </section>`
}

const prototypePicks = new Map(), prototypeDrafts = new Map(), prototypeSections = new Map()
const prototypeKey = (board,id) => JSON.stringify([board,id])
const prototypeSaved = (board,id) => (doc.interactions ?? []).find(link=>link.board===board && link.id===id)
let prototypeError = '', prototypeSession, prototypeDownload, prototypeDownloadMessage
window.addEventListener('beforeunload',event=>{
  if (!prototypeDrafts.size) return
  event.preventDefault()
  event.returnValue = ''
})

function missingPrototypeDrafts() {
  const boards = new Set(artboards().map(board=>board.id))
  return [...prototypeDrafts.keys()].filter(key=>{
    const [board,id] = JSON.parse(key)
    return !boards.has(board) || !layers.has(id)
  })
}

function prototypeEditor(board) {
  const layers = doc.layers, picked = prototypePicks.get(board.id) ?? doc.selection
  const layer = layers.find(item=>item.id===picked) ?? layers[0]
  const key = prototypeKey(board.id,layer?.id), saved = prototypeSaved(board.id,layer?.id)
  const draft = prototypeDrafts.get(key), stale = draft && draft.revision !== doc.revision
  const values = {...(saved ?? {action:'navigate',target:''}),...draft?.fields}
  const targets = artboards()
  const status = prototypeError || (stale ? 'The project changed. Review the latest saved link before applying.' : '')
  return `<details class="block canvas-prototype" data-prototype-board="${escape(board.id)}" ${prototypeSections.get(board.id)?'open':''}>
    <summary id="prototype-summary">Prototype ${(doc.interactions ?? []).filter(link=>link.board===board.id).length || ''}</summary>
    <div class="prototype-player-actions">
      <button type="button" id="prototype-preview" data-action="prototype-preview" class="cta" aria-haspopup="dialog">${icon('play')}Preview artboard</button>
      <button type="button" id="prototype-download" data-action="prototype-download" ${prototypeDownload?'disabled':''}>${icon('download')}Download player</button>
    </div>
    <p class="muted prototype-download-help">Offline HTML includes every artboard, even unlinked ones.</p>
    <p id="prototype-download-status" class="muted" role="status" ${prototypeDownloadMessage?.board===board.id?'':'hidden'}>${escape(prototypeDownloadMessage?.text ?? '')}</p>
    ${missingPrototypeDrafts().length ? '<p class="muted">Some draft hotspots were removed. <button type="button" data-action="prototype-discard-missing">Discard unavailable drafts</button></p>' : ''}
    ${layer ? `<label class="prototype-field">Hotspot layer<select id="prototype-layer">
      ${layers.map(item=>`<option value="${escape(item.id)}" ${item.id===layer.id?'selected':''}>${escape(title(item))}${item.visible?'':' (hidden)'}</option>`).join('')}
    </select></label>
    <form id="prototype-form" data-board="${escape(board.id)}" data-id="${escape(layer.id)}" data-revision="${draft?.revision ?? doc.revision}">
      <fieldset>
        <label class="prototype-field">On click<select id="prototype-action" name="action">
          <option value="navigate" ${values.action==='navigate'?'selected':''}>Go to artboard</option>
          <option value="back" ${values.action==='back'?'selected':''}>Go back</option>
        </select></label>
        <label class="prototype-field" id="prototype-target-field" ${values.action === 'navigate'?'':'hidden'}>Destination<select id="prototype-target" name="target"
          ${values.action === 'navigate'?'required':'disabled'}>
          <option value="">Choose an artboard</option>
          ${targets.map(item=>`<option value="${escape(item.id)}" ${item.id===values.target?'selected':''}>${escape(item.name)}${item.id===board.id?' (current)':''}</option>`).join('')}
        </select></label>
        <div class="prototype-actions">
          <button type="submit" id="prototype-save" ${!draft || stale ? 'disabled' : ''}>Save link</button>
          ${saved ? `<button type="button" id="prototype-clear" data-action="prototype-clear" ${draft?'disabled':''}>Clear link</button>` : ''}
          <button type="button" id="prototype-discard" data-action="prototype-discard" ${draft?'':'hidden'}>Discard</button>
          ${stale ? '<button type="button" id="prototype-review" data-action="prototype-review">Review latest</button>' : ''}
        </div>
      </fieldset>
      <p class="muted" id="prototype-status" role="status" ${status?'':'hidden'}>${escape(status)}
        ${stale ? escape(saved?.action === 'back' ? ' Saved link goes back.' : saved ? ` Saved destination ${artboards().find(item=>item.id===saved.target)?.name ?? saved.target}.` : ' No link is saved.') : ''}</p>
    </form>` : '<p class="muted">Add a layer to create a clickable hotspot.</p>'}
  </details>`
}

function prototypeDialog() {
  return `<dialog id="prototype-dialog" aria-labelledby="prototype-preview-heading">
    <header class="prototype-dialog-header">
      <div><h2 id="prototype-preview-heading" tabindex="-1">Prototype preview</h2><p id="prototype-preview-board" class="muted"></p></div>
      <div class="prototype-dialog-controls">
        <label><input type="checkbox" id="prototype-show-hotspots" checked> Hotspots</label>
        <button type="button" id="prototype-restart">Restart</button>
        <button type="button" id="prototype-close" class="cta">Close</button>
      </div>
    </header>
    <div id="prototype-preview-viewport">
      <div id="prototype-preview-sheet" hidden>
        <img id="prototype-board-image" alt="">
        <div id="prototype-hotspots" role="group" aria-label="Artboard hotspots"></div>
      </div>
    </div>
    <p id="prototype-preview-status" role="status" class="muted"></p>
  </dialog>`
}

function editPrototypeField(input) {
  if (input.id === 'prototype-layer') {
    if (mode === 'canvas' && !busy) {
      prototypePicks.set(activeBoard().id,input.value)
      prototypeError = ''
      panels()
    }
    return true
  }
  const form = input.closest('#prototype-form')
  if (!form || !input.name || busy) return Boolean(form)
  const {board,id,revision} = form.dataset, key = prototypeKey(board,id)
  const draft = prototypeDrafts.get(key) ?? {revision:Number(revision),fields:{}}
  draft.fields = {action:form.elements.action.value,target:form.elements.target.value}
  prototypeDrafts.set(key,draft)
  prototypeError = ''
  if (input.name === 'action') {
    const navigate = draft.fields.action === 'navigate'
    $('#prototype-target-field').hidden = !navigate
    form.elements.target.disabled = !navigate
    form.elements.target.required = navigate
  }
  if (draft.revision === doc.revision) {
    $('#prototype-save').disabled = false
    $('#prototype-status').hidden = true
  }
  if ($('#prototype-clear')) $('#prototype-clear').disabled = true
  $('#prototype-discard').hidden = false
  return true
}

async function applyPrototypeLink(form,clear = false) {
  if (mode !== 'canvas' || busy || drag || !form) return
  const {board,id,revision} = form.dataset, key = prototypeKey(board,id)
  const draft = prototypeDrafts.get(key), saved = prototypeSaved(board,id)
  if (Number(revision)!==doc.revision || board!==activeBoard().id || !layers.has(id)) return
  if (clear ? !saved || draft : !draft) return
  const change = {op:clear?'clear_interaction':'set_interaction',board,id}
  if (!clear) {
    const {action,target} = {action:'navigate',...saved,...draft.fields}
    if (action === 'navigate' && !artboards().some(item=>item.id===target)) return
    Object.assign(change,{trigger:'click',action},action==='navigate'?{target}:{})
  }
  prototypeError = ''
  if (await apply([change],Number(revision),error=>{prototypeError=error})) prototypeDrafts.delete(key)
  if (mode === 'canvas') panels()
}

function prototypeAuthorAction(action) {
  if (action === 'prototype-discard-missing') {
    for (const key of missingPrototypeDrafts()) prototypeDrafts.delete(key)
    panels()
    return
  }
  const form = $('#prototype-form')
  if (!form || busy) return
  const key = prototypeKey(form.dataset.board,form.dataset.id), draft = prototypeDrafts.get(key)
  if (action === 'prototype-clear') { applyPrototypeLink(form,true); return }
  if (!draft) return
  if (action === 'prototype-discard') prototypeDrafts.delete(key)
  if (action === 'prototype-review') draft.revision = doc.revision
  prototypeError = ''
  panels()
  const focus = $('#prototype-save:enabled') ?? $('#prototype-layer')
  focus?.focus()
}

async function prototypeResponse(url, options) {
  const response = await fetch(projectPrefix + url,options)
  if (!response.ok) {
    const data = await response.json().catch(()=>null)
    throw Object.assign(new Error(data?.error || `Could not load the preview (HTTP ${response.status}).`),{status:response.status})
  }
  return response
}

function syncPrototypeDownload(board,text) {
  prototypeDownloadMessage = text ? {board,text} : null
  if (mode !== 'canvas' || activeBoard().id !== board) return
  const status = $('#prototype-download-status'), button = $('#prototype-download')
  if (status) {
    status.textContent = text
    status.hidden = !text
  }
  if (button) button.disabled = Boolean(prototypeDownload)
}

async function downloadPrototypePlayer() {
  if (mode !== 'canvas' || busy || drag || prototypeDownload) return
  const board = activeBoard().id, revision = doc.revision, controller = new AbortController()
  const download = {controller}
  prototypeDownload = download
  syncPrototypeDownload(board,'Preparing offline player…')
  let message = ''
  try {
    const query = new URLSearchParams({revision,start:board})
    const response = await prototypeResponse('/prototype.html?'+query,{signal:controller.signal})
    const blob = await response.blob()
    const disposition = response.headers.get('Content-Disposition') ?? ''
    if (blob.type.split(';')[0] !== 'text/html' || !blob.size || !/^attachment\b/i.test(disposition))
      throw Error('Studio did not return an offline player.')
    if (!controller.signal.aborted && mode === 'canvas' && activeBoard().id === board) {
      const filename = /filename="([a-z0-9][a-z0-9._-]*\.html)"/i.exec(disposition)?.[1]
      saveDownload(blob, filename || project.filename.replace(/\.svg$/i,'')+'-prototype.html')
    }
  } catch (error) {
    if (!controller.signal.aborted) message = error.status === 409
      ? 'The project changed. Download again from the latest revision.'
      : error.message || 'Could not download the offline player.'
  } finally {
    if (prototypeDownload === download) {
      prototypeDownload = null
      syncPrototypeDownload(board,message)
    }
  }
}

function fitPrototypePreview() {
  const viewport = $('#prototype-preview-viewport'), sheet = $('#prototype-preview-sheet')
  const board = prototypeSession?.boards.get(prototypeSession.board)
  if (!board || sheet.hidden) return
  const scale = Math.min((viewport.clientWidth-16)/board.width,(viewport.clientHeight-16)/board.height)
  if (scale > 0) { sheet.style.width = board.width*scale+'px'; sheet.style.height = board.height*scale+'px' }
}

function prototypePreviewStatus(message) {
  const status = $('#prototype-preview-status')
  if (status.textContent !== message) status.textContent = message
}

function syncPrototypePreview() {
  const session = prototypeSession
  if (!session) return
  const stale = session.revision !== doc.revision || session.stale
  const capped = session.clicks.length >= 128
  for (const button of $('#prototype-hotspots').children) {
    const disabled = Boolean(session.read || stale || capped || button.dataset.unavailable)
    if (button.disabled !== disabled) button.disabled = disabled
  }
  if (stale) prototypePreviewStatus('The project changed. Restart to preview the latest revision.')
  else if (capped) prototypePreviewStatus('128 clicks reached. Restart to continue.')
}

function paintPrototypeHotspots(session, result) {
  const board = session.boards.get(result.board), parent = $('#prototype-hotspots')
  parent.replaceChildren()
  for (const hit of result.hotspots) {
    if (typeof hit.id !== 'string' || ![hit.x,hit.y,hit.width,hit.height].every(Number.isFinite)
      || hit.width<=0 || hit.height<=0) continue
    const item = document.createElement('button')
    item.type = 'button'
    item.dataset.hotspot = hit.id
    if (hit.action === 'back' && !result.history.length) item.dataset.unavailable = 'Back has no previous artboard'
    const target = session.boards.get(hit.target)?.name ?? hit.target
    const label = hit.action === 'back' ? 'Go back' : `Go to ${target}`
    item.setAttribute('aria-label',`${session.names.get(hit.id) ?? hit.id}. ${label}`)
    item.title = item.dataset.unavailable || label
    Object.assign(item.style,{left:100*hit.x/board.width+'%',top:100*hit.y/board.height+'%',
      width:100*hit.width/board.width+'%',height:100*hit.height/board.height+'%'})
    parent.append(item)
  }
  $('#prototype-preview-board').textContent = board.name
  const count = parent.querySelectorAll(':not([data-unavailable])').length
  prototypePreviewStatus(count ? `${count} clickable ${count===1?'layer':'layers'}`
    : parent.childElementCount ? 'Back is available after visiting another artboard.' : 'No clickable layers on this artboard.')
  fitPrototypePreview()
}

async function runPrototypePreview(session, clicks) {
  session.read?.abort()
  const controller = new AbortController()
  session.read = controller
  const current = () => prototypeSession===session && !controller.signal.aborted
  const sheet = $('#prototype-preview-sheet')
  prototypePreviewStatus('Loading preview…')
  syncPrototypePreview()
  try {
    const response = await prototypeResponse('/prototype',{method:'POST',headers:{'Content-Type':'application/json'},
      body:JSON.stringify({revision:session.revision,start:session.start,clicks}),signal:controller.signal})
    const result = await response.json()
    if (!current()) return
    if (result.revision!==session.revision || !session.boards.has(result.board) || !Array.isArray(result.hotspots) || !Array.isArray(result.history))
      throw Error('Studio did not return an artboard preview.')
    if (session.board !== result.board || !session.imageUrl) {
      const query = new URLSearchParams({revision:session.revision,board:result.board})
      const image = await prototypeResponse('/export.png?'+query,{signal:controller.signal})
      const blob = await image.blob()
      if (blob.type.split(';')[0] !== 'image/png' || !blob.size) throw Error('Studio did not return an artboard image.')
      if (!current()) return
      const url = URL.createObjectURL(blob)
      const decoded = new Image()
      decoded.src = url
      try { await decoded.decode() }
      catch(error) { URL.revokeObjectURL(url); throw error }
      if (!current()) { URL.revokeObjectURL(url); return }
      $('#prototype-board-image').src = url
      if (session.imageUrl) URL.revokeObjectURL(session.imageUrl)
      session.imageUrl = url
    }
    session.board = result.board
    session.clicks = clicks
    sheet.hidden = false
    paintPrototypeHotspots(session,result)
    $('#prototype-preview-heading').focus({preventScroll:true})
  } catch (error) {
    if (current()) {
      if (error.status===409) {
        session.stale = true
        await reloadState().catch(()=>{})
      } else prototypePreviewStatus(error.message || 'Could not load artboard preview.')
    }
  } finally {
    if (current()) {
      session.read = null
      syncPrototypePreview()
    }
  }
}

function startPrototypePreview(opener, start = activeBoard().id) {
  if (mode!=='canvas' || busy || drag) return
  const dialog = $('#prototype-dialog')
  const prior = prototypeSession
  prior?.read?.abort()
  if (prior?.imageUrl) URL.revokeObjectURL(prior.imageUrl)
  if (!artboards().some(board=>board.id===start)) start = activeBoard().id
  const session = {start,revision:doc.revision,clicks:[],opener:opener ?? prior?.opener,
    boards:new Map(artboards().map(board=>[board.id,board])),
    names:new Map(doc.layers.map(layer=>[layer.id,title(layer)]))}
  prototypeSession = session
  $('#prototype-preview-sheet').hidden = true
  $('#prototype-preview-board').textContent = ''
  $('#prototype-board-image').removeAttribute('src')
  $('#prototype-hotspots').replaceChildren()
  if (!dialog.open) dialog.showModal()
  runPrototypePreview(session,[])
}

function setupPrototypePreview() {
  const dialog = $('#prototype-dialog'), hotspots = $('#prototype-hotspots')
  $('#prototype-close').addEventListener('click',()=>dialog.close())
  $('#prototype-restart').addEventListener('click',()=>startPrototypePreview(null,prototypeSession?.start))
  $('#prototype-show-hotspots').addEventListener('input',event=>{
    hotspots.classList.toggle('prototype-outlines-off',!event.target.checked)
  })
  hotspots.addEventListener('click',event=>{
    const button = event.target.closest('[data-hotspot]'), session = prototypeSession
    if (!button || !session || session.read || session.stale || session.revision!==doc.revision || session.clicks.length>=128) return
    runPrototypePreview(session,[...session.clicks,button.dataset.hotspot])
  })
  dialog.addEventListener('close',()=>{
    const session = prototypeSession
    prototypeSession = null
    session?.read?.abort()
    if (session?.imageUrl) URL.revokeObjectURL(session.imageUrl)
    $('#prototype-board-image').removeAttribute('src')
    const opener = session?.opener?.getClientRects().length ? session.opener : $('#prototype-preview')
    const focus = opener?.getClientRects().length ? opener : $('[data-action=panel]')
    focus?.focus({preventScroll:true})
  })
  dialog.addEventListener('keydown',event=>event.stopPropagation())
  new ResizeObserver(fitPrototypePreview).observe($('#prototype-preview-viewport'))
}

const projectColorDrafts = new Map(), projectColorBindingDrafts = new Map()
let projectColorPick, projectColorLayer, projectColorField = 'fill', projectColorsOpen = false, projectColorError = ''
const projectColorHex = /^#(?:[0-9a-f]{3}|[0-9a-f]{6})$/i
const projectColorId = /^[a-z_][a-z0-9_.-]*$/i
const projectColors = () => doc.color_tokens ?? []
const projectColorModes = () => [{id:'base',name:'Base'}, ...(doc.color_modes ?? [])]
const activeColorMode = () => doc.active_color_mode ?? 'base'
const colorDraftKey = (id, colorMode) => JSON.stringify([id,id?colorMode:'base'])
const colorModeDrafts = new Map()
let colorModeEditor
function activeTokenValue(token, values) {
  return values && Object.hasOwn(values,token.id) ? values[token.id] : token.value
}
function colorSwatch(value) {
  return projectColorHex.test(value) ? value : '#808080'
}

function colorModeControls(modes,active) {
  const draft=colorModeDrafts.get(colorModeEditor), adding=colorModeEditor===''
  const stale=draft && draft.revision!==doc.revision
  const subject=modes.find(item=>item.id===colorModeEditor)
  const origin=modes.some(item=>item.id===draft?.from)
  const options=selected=>modes.map(item=>`<option value="${escape(item.id)}" ${item.id===selected?'selected':''}>${escape(item.name)}</option>`).join('')
  return `<div class="project-color-modes">
    <label class="project-color-field">Color mode<select id="project-color-mode">${options(active)}</select></label>
    <div class="project-color-actions">
      <button type="button" id="project-color-mode-new" data-action="project-color-mode-new" ${draft || modes.length>=33?'disabled':''}>New mode</button>
      ${active==='base'?'':`<button type="button" id="project-color-mode-rename" data-action="project-color-mode-rename" ${draft?'disabled':''}>Rename mode</button>
        <button type="button" id="project-color-mode-remove" data-action="project-color-mode-remove" title="Removing the active mode restores Base">Remove mode</button>`}
    </div>
    ${draft?`<form id="project-color-mode-form">
      <h4>${adding?'New color mode':'Rename '+escape(subject?.name ?? colorModeEditor)}</h4>
      <div class="project-color-pair">
        ${adding?`<label class="project-color-field">ID<input id="project-color-mode-id" name="modeId" value="${escape(draft.id)}" spellcheck="false" required></label>`:''}
        <label class="project-color-field">Name<input id="project-color-mode-name" name="modeName" value="${escape(draft.name)}" ${adding?'placeholder="Optional"':'required'}></label>
      </div>
      ${adding?`<label class="project-color-field">Copy colors from<select id="project-color-mode-from" name="from">
        ${origin?'':'<option value="" selected disabled>Mode was removed</option>'}${options(draft.from)}</select></label>`:''}
      <div class="project-color-actions">
        <button type="submit" id="project-color-mode-save" ${stale || (adding?!origin:!subject)?'disabled':''}>${adding?'Add mode':'Save name'}</button>
        <button type="button" id="project-color-mode-discard" data-action="project-color-mode-discard">Cancel</button>
        ${stale?'<button type="button" id="project-color-mode-review" data-action="project-color-mode-review">Review latest</button>':''}
      </div>
      ${stale?`<p class="muted">${subject?'Saved name '+escape(subject.name)+'. ':''}${!adding&&!subject?'This mode was removed. Cancel to discard the draft.':'The project changed. Review before saving.'}</p>`:''}
    </form>`:''}
  </div>`
}

async function saveProjectMode(change,revision,onSave) {
  if (revision!==doc.revision || busy || drag || mode!=='canvas') return
  projectColorError=''
  if (await apply([change],revision,error=>{projectColorError=error})) onSave?.()
  if (mode==='canvas') panels()
}

function submitProjectMode() {
  const draft=colorModeDrafts.get(colorModeEditor)
  if (!draft || draft.revision!==doc.revision) return
  const editor=colorModeEditor, adding=editor==='', id=adding?draft.id.trim():editor, name=draft.name.trim()
  const modes=projectColorModes()
  if (!projectColorId.test(id) || id.length>512 || validateNodeAppearance({name}) ||
      (adding ? modes.some(item=>item.id===id) || !modes.some(item=>item.id===draft.from) : !name || !modes.some(item=>item.id===id))) {
    projectColorError='Use a unique mode ID and a valid name.'
    panels()
    return
  }
  const change=adding?{op:'add_color_mode',id,from:draft.from,...(name?{name}:{})}:{op:'rename_color_mode',id,name}
  saveProjectMode(change,draft.revision,()=>{
    colorModeDrafts.delete(editor)
    if (colorModeEditor===editor) colorModeEditor=undefined
  })
}

function projectModeAction(action) {
  const active=activeColorMode()
  if (action==='project-color-mode-remove') {
    if (active!=='base') saveProjectMode({op:'remove_color_mode',id:active},doc.revision)
    return
  }
  if (action==='project-color-mode-new' || action==='project-color-mode-rename') {
    colorModeEditor=action==='project-color-mode-new'?'':active
    if (!colorModeDrafts.has(colorModeEditor)) {
      const modes=projectColorModes(), ids=new Set(modes.map(item=>item.id))
      let counter=1
      while (ids.has('mode-'+counter)) counter++
      colorModeDrafts.set(colorModeEditor,{revision:doc.revision,id:'mode-'+counter,
        name:colorModeEditor?(modes.find(item=>item.id===active)?.name ?? ''):'',from:active})
    }
  } else if (action==='project-color-mode-discard') {
    colorModeDrafts.delete(colorModeEditor)
    colorModeEditor=undefined
  } else if (action==='project-color-mode-review') {
    const draft=colorModeDrafts.get(colorModeEditor)
    if (draft) draft.revision=doc.revision
  }
  projectColorError=''
  panels()
  if(action==='project-color-mode-new') $('#project-color-mode-id')?.focus()
  if(action==='project-color-mode-rename') $('#project-color-mode-name')?.focus()
}

const colorBindingKey = (layer,field) => JSON.stringify([layer,field])
function projectColorUsage() {
  const usage = new Map()
  for (const layer of doc.layers) {
    for (const id of [layer.fill_token,layer.stroke_token]) {
      if (id) usage.set(id,(usage.get(id) ?? 0)+1)
    }
  }
  return usage
}

window.addEventListener('beforeunload',event=>{
  if (!projectColorDrafts.size && !projectColorBindingDrafts.size && !colorModeDrafts.size) return
  event.preventDefault()
  event.returnValue = ''
})

function paintTokenTag(layer,field) {
  if (mode !== 'draw') return ''
  const token = projectColors().find(item=>item.id===layer[field+'_token'])
  return token ? `<p class="paint-token-tag"><span style="--token-color:${colorSwatch(layer[field])}"></span>
    Linked to ${escape(token.name)}</p>` : ''
}

function defaultProjectColorId() {
  let number = 1
  const ids = new Set(projectColors().map(token=>token.id))
  while (ids.has('color-'+number)) number++
  return 'color-'+number
}

function projectColorBindingOptions(colors) {
  const eligible = doc.layers.filter(layer=>layer.kind!=='raster')
  const layer = eligible.find(layer=>layer.id===(projectColorLayer ?? doc.selection)) ?? eligible[0]
  if (!layer) return '<p class="muted">Add vector artwork to link a fill or stroke.</p>'
  const field = projectColorField, saved = layer[field+'_token']
  const draft = projectColorBindingDrafts.get(colorBindingKey(layer.id,field))
  const token = draft?.token ?? saved ?? ''
  const stale = draft && draft.revision!==doc.revision
  const locked = lockedNodes.has(layer.id)
  return `<form id="project-color-binding" data-id="${escape(layer.id)}" data-field="${field}" data-revision="${draft?.revision ?? doc.revision}">
    <h4>Link a paint</h4>
    <div class="project-color-pair">
      <label class="project-color-field">Layer<select id="project-color-layer">
        ${eligible.map(item=>`<option value="${escape(item.id)}" ${item.id===layer.id?'selected':''}>${escape(title(item))}</option>`).join('')}
      </select></label>
      <label class="project-color-field">Paint<select id="project-color-field">
        <option value="fill" ${field==='fill'?'selected':''}>Fill</option><option value="stroke" ${field==='stroke'?'selected':''}>Stroke</option>
      </select></label>
    </div>
    <label class="project-color-field">Project color<select id="project-color-bind-token" name="token" required ${locked?'disabled':''}>
      <option value="">Choose a color</option>
      ${token && !colors.some(item=>item.id===token)?'<option value="" selected disabled>Color was removed</option>':''}
      ${colors.map(item=>`<option value="${escape(item.id)}" ${token===item.id?'selected':''}>${escape(item.name)}</option>`).join('')}
    </select></label>
    <div class="project-color-actions">
      <button type="submit" id="project-color-bind" ${locked || !token || token===saved || stale?'disabled':''}>Link paint</button>
      <button type="button" id="project-color-unbind" data-action="project-color-unbind" ${locked || !saved || draft?'disabled':''}>Unlink</button>
      <button type="button" id="project-color-bind-discard" data-action="project-color-bind-discard" ${draft?'':'hidden'}>Discard</button>
      ${stale?'<button type="button" id="project-color-bind-review" data-action="project-color-bind-review">Review latest</button>':''}
    </div>
    ${field==='fill' && layer.gradient && !locked ? '<p class="muted">Linking this fill replaces its gradient with a solid color.</p>' : ''}
    ${locked?'<p class="muted">Unlock this layer to change its links.</p>':stale?`<p class="muted" role="status">Saved link ${escape(colors.find(item=>item.id===saved)?.name ?? 'None')}. Review before applying.</p>`:''}
  </form>`
}

function missingProjectColorDrafts(colors = projectColors()) {
  const ids = new Set(colors.map(item=>item.id))
  const modes=new Set(projectColorModes().map(item=>item.id))
  return {colors:[...projectColorDrafts.keys()].filter(key=>{
    const [id,colorMode]=JSON.parse(key)
    return (id && !ids.has(id)) || !modes.has(colorMode)
  }),
    links:[...projectColorBindingDrafts].filter(([key,draft])=>!layers.has(JSON.parse(key)[0]) ||
      draft.token && !ids.has(draft.token)).map(([key])=>key)}
}

let colorExportOpen=false, colorExportCollection='', colorExportStatus='', colorExportRequest
function colorExportPanel(hasColors) {
  return `<details id="project-color-export" ${colorExportOpen?'open':''}>
    <summary>Export colors</summary>
    <p class="muted">Download all saved color modes as DTCG JSON or CSS custom properties.</p>
    <label class="project-color-field">Collection name<input id="project-color-collection" value="${escape(colorExportCollection)}" placeholder="Project"></label>
    <div class="project-color-actions">
      <button type="button" id="project-color-export-json" data-action="project-color-export:json" ${!hasColors||colorExportRequest?'disabled':''}>Download JSON</button>
      <button type="button" id="project-color-export-css" data-action="project-color-export:css" ${!hasColors||colorExportRequest?'disabled':''}>Download CSS</button>
    </div>
    ${hasColors?'':'<p class="muted">Add a project color to export.</p>'}
    <p id="project-color-export-status" role="status" class="muted" ${colorExportStatus?'':'hidden'}>${escape(colorExportStatus)}</p>
  </details>`
}

function syncColorExport(message) {
  colorExportStatus=message
  const status=$('#project-color-export-status')
  if (status) {
    status.textContent=message
    status.hidden=!message
  }
  for (const format of ['json','css']) {
    const button=$('#project-color-export-'+format)
    if (button) button.disabled=Boolean(colorExportRequest)||!projectColors().length
  }
}

async function downloadProjectColors(format) {
  if (!['json','css'].includes(format) || mode!=='canvas' || busy || drag || colorExportRequest || !projectColors().length) return
  const revision=doc.revision, request=new AbortController()
  const query=new URLSearchParams({revision})
  const collection=colorExportCollection.trim()
  if (collection) query.set('collection',collection)
  colorExportRequest=request
  syncColorExport('Preparing download…')
  let message=''
  try {
    const response=await fetch(projectPrefix+'/colors.'+format+'?'+query,{signal:request.signal})
    if (!response.ok) {
      const data=await response.json().catch(()=>null)
      throw Error(response.status===409 ? 'The project changed. Download again from the latest revision.' :
        (data?.error || `Could not export colors (HTTP ${response.status}).`))
    }
    const blob=await response.blob()
    const disposition=response.headers.get('Content-Disposition') ?? ''
    const mediaType=format==='json'?'application/json':'text/css'
    const filename=new RegExp('filename="([a-z0-9][a-z0-9._-]*[.]'+format+')"','i').exec(disposition)?.[1]
    if (blob.type.split(';')[0]!==mediaType || !blob.size || !/^attachment\b/i.test(disposition))
      throw Error('Studio did not return a color palette file.')
    if (!request.signal.aborted && mode==='canvas') {
      if (doc.revision!==revision) throw Error('The project changed. Download again from the latest revision.')
      saveDownload(blob,filename || 'project-colors.'+format)
    }
  } catch(error) {
    if (!request.signal.aborted) message=error.message || 'Could not export colors.'
  } finally {
    if (colorExportRequest===request) {
      colorExportRequest=undefined
      syncColorExport(message)
    }
  }
}

const paletteImportLimit=8*1024*1024
let paletteImport
function paletteImportDialog() {
  return `<dialog id="project-color-import-dialog" aria-labelledby="project-color-import-title">
    <h2 id="project-color-import-title">Import project colors</h2>
    <div class="project-color-import-body">
      <p>Choose a DTCG JSON file with one collection of opaque sRGB colors. Nested groups become slash-separated names. Aliases are unsupported. Up to 8 MiB.</p>
      <label class="project-color-field">Palette file<input id="project-color-import-file" type="file" accept=".json,application/json" aria-describedby="project-color-import-filename"></label>
      <p id="project-color-import-filename" class="muted" hidden></p>
      <p id="project-color-import-status" role="status" aria-live="polite" hidden></p>
      <section id="project-color-import-result" aria-label="Palette preview" hidden></section>
      <label id="project-color-import-update-label" hidden><input type="checkbox" id="project-color-import-updates"> Update matching colors</label>
      <p id="project-color-import-update-help" class="muted" hidden>Matching names keep their IDs and paint links. Linked artwork uses the updated colors.</p>
    </div>
    <div class="project-color-actions project-color-import-footer">
      <button type="button" id="project-color-import-close">Cancel</button>
      <button type="button" id="project-color-import-preview" hidden>Preview again</button>
      <button type="button" id="project-color-import-confirm" class="cta" disabled>Import colors</button>
    </div>
  </dialog>`
}

function syncPaletteImport() {
  const state=paletteImport
  if (!state) return
  const preview=state.preview, stale=state.stale || preview && preview.revision!==doc.revision
  const filename=$('#project-color-import-filename')
  filename.textContent=state.filename ?? ''
  filename.hidden=!state.filename || Boolean($('#project-color-import-file').files[0])
  const status=$('#project-color-import-status'), consent=$('#project-color-import-updates')
  const message=state.message || (stale?'The project changed. Preview again before importing.':'')
  status.textContent=message
  status.hidden=!message
  if (stale || !preview || !preview.updated) consent.checked=false
  consent.disabled=Boolean(stale || state.read || state.saving)
  $('#project-color-import-confirm').disabled=Boolean(!preview || stale || state.read || state.saving || busy || (preview.updated && !consent.checked))
  $('#project-color-import-preview').hidden=!state.json || Boolean(preview && !stale && !state.message)
  $('#project-color-import-preview').disabled=Boolean(state.read || state.saving)
  $('#project-color-import-file').disabled=Boolean(state.saving)
  $('#project-color-import-close').disabled=Boolean(state.saving)
}

function showPaletteImportPreview(preview,page=0) {
  const result=$('#project-color-import-result')
  result.hidden=!preview
  $('#project-color-import-update-label').hidden=!preview?.updated
  $('#project-color-import-update-help').hidden=!preview?.updated
  if (!preview) {
    result.replaceChildren()
    return
  }
  const start=page*100, displayed=preview.colors.slice(start,start+100)
  result.innerHTML=`<h3>${escape(preview.collection)}</h3>
    <p>${preview.added} new · ${preview.updated} ${preview.updated===1?'update':'updates'}</p>
    <ul class="project-color-import-list" tabindex="0" aria-label="Colors in the collection">
      ${displayed.map(color=>`<li><span class="project-color-import-swatch" style="--token-color:${colorSwatch(color.value)}"></span>
        <span>${escape(color.name)}</span><code>${escape(color.value)}</code>${color.update?'<small>Update</small>':''}</li>`).join('')}
    </ul>
    ${preview.colors.length>100?`<div class="project-color-actions">
      <button type="button" data-palette-page="${page-1}" ${page?'':'disabled'}>Previous</button>
      <button type="button" data-palette-page="${page+1}" ${start+displayed.length<preview.colors.length?'':'disabled'}>Next</button>
      <p class="muted">${start+1}–${start+displayed.length} of ${preview.colors.length}</p>
    </div>`:''}
    <p class="muted">Modes ${escape(['Base',...preview.modes.map(item=>item.name)].join(', '))}. The active mode stays selected.</p>`
}

async function previewPaletteImport(state,refresh=false) {
  if (paletteImport!==state || !state.json || state.saving) return
  state.read?.abort()
  const read=new AbortController()
  state.read=read
  state.preview=null
  state.stale=false
  state.message='Preparing preview…'
  showPaletteImportPreview(null)
  syncPaletteImport()
  try {
    if (refresh) await reloadState()
    if (paletteImport!==state || state.read!==read) return
    const revision=doc.revision
    const response=await fetch(projectPrefix+'/preview-colors',{method:'POST',headers:{'Content-Type':'application/json'},
      body:JSON.stringify({revision,json:state.json}),signal:read.signal})
    const data=await response.json().catch(()=>null)
    if (paletteImport!==state || state.read!==read) return
    if (response.status===409) {
      state.stale=true
      state.message=''
      return
    }
    if (!response.ok) throw Error(data?.error || `Could not preview colors (HTTP ${response.status}).`)
    if (!data || data.revision!==revision || !Array.isArray(data.colors) || !Array.isArray(data.modes))
      throw Error('Studio did not return a palette preview.')
    state.preview=data
    state.message=''
    showPaletteImportPreview(data)
  } catch(error) {
    if (!read.signal.aborted && paletteImport===state && state.read===read)
      state.message=error.message || 'Could not preview the palette.'
  } finally {
    if (paletteImport===state && state.read===read) {
      state.read=undefined
      syncPaletteImport()
    }
  }
}

function openPaletteImport() {
  if (mode!=='canvas' || busy || drag || paletteImport) return
  paletteImport={}
  const dialog=$('#project-color-import-dialog')
  $('#project-color-import-file').value=''
  showPaletteImportPreview(null)
  syncPaletteImport()
  dialog.showModal()
  $('#project-color-import-file').focus()
}

function setupPaletteImport() {
  const dialog=$('#project-color-import-dialog')
  $('#project-color-import-close').addEventListener('click',()=>dialog.close())
  dialog.addEventListener('cancel',event=>{if(paletteImport?.saving) event.preventDefault()})
  dialog.addEventListener('close',()=>{
    paletteImport?.read?.abort()
    paletteImport=undefined
    $('#project-color-import')?.focus({preventScroll:true})
  })
  $('#project-color-import-file').addEventListener('click',event=>{event.target.value=''})
  $('#project-color-import-file').addEventListener('change',async event=>{
    const state=paletteImport, file=event.target.files[0]
    if (!state || !file || state.saving) return
    state.read?.abort()
    const read=new AbortController()
    state.read=read
    state.json=undefined
    state.filename=file.name
    state.preview=null
    state.stale=false
    state.message='Reading palette…'
    showPaletteImportPreview(null)
    syncPaletteImport()
    try {
      if (!file.size || file.size>paletteImportLimit) throw Error('Choose a JSON file between 1 byte and 8 MiB.')
      const bytes=await file.arrayBuffer()
      if (read.signal.aborted || paletteImport!==state) return
      try {state.json=new TextDecoder('utf-8',{fatal:true}).decode(bytes)}
      catch {throw Error('Choose a UTF-8 encoded JSON file.')}
      state.message=''
      await previewPaletteImport(state)
    } catch(error) {
      if (!read.signal.aborted && paletteImport===state) state.message=error.message
    } finally {
      if (paletteImport===state && state.read===read) {
        state.read=undefined
        syncPaletteImport()
      }
    }
  })
  $('#project-color-import-preview').addEventListener('click',()=>previewPaletteImport(paletteImport,true))
  $('#project-color-import-updates').addEventListener('input',syncPaletteImport)
  $('#project-color-import-result').addEventListener('click',event=>{
    const button=event.target.closest('[data-palette-page]'), preview=paletteImport?.preview
    if (!button || !preview) return
    const page=Number(button.dataset.palettePage)
    showPaletteImportPreview(preview,page)
    $('.project-color-import-list')?.focus()
  })
  $('#project-color-import-confirm').addEventListener('click',async()=>{
    const state=paletteImport, preview=state?.preview, update=$('#project-color-import-updates').checked
    if (!preview || state.stale || preview.revision!==doc.revision || state.read || state.saving || busy || drag || (preview.updated && !update)) return
    state.saving=true
    state.message='Importing colors…'
    syncPaletteImport()
    let error=''
    const saved=await apply([{op:'import_colors',json:state.json,update}],preview.revision,message=>{error=message})
    if (paletteImport!==state) return
    state.saving=false
    if (saved) {
      projectColorError=`Imported ${preview.added} new colors and updated ${preview.updated}.`
      dialog.close()
      if (mode==='canvas') panels()
    } else {
      state.stale=true
      state.message=error || 'Could not import the palette. Preview again before retrying.'
      syncPaletteImport()
    }
  })
}

function projectColorsInspector() {
  const colors = projectColors()
  const active=activeColorMode(), modes=projectColorModes()
  const values=modes.find(item=>item.id===active)?.values
  const retained = projectColorPick === '' || colors.some(token=>token.id===projectColorPick) || projectColorDrafts.has(colorDraftKey(projectColorPick,active))
  const id = retained ? projectColorPick : colors[0]?.id ?? ''
  const saved = colors.find(item=>item.id===id), draft = projectColorDrafts.get(colorDraftKey(id,active))
  const otherDrafts=[...projectColorDrafts.keys()].some(key=>{
    const [token,colorMode]=JSON.parse(key)
    return token && colorMode!==active && modes.some(item=>item.id===colorMode)
  })
  const missing = Boolean(id && !saved), stale = draft && draft.revision!==doc.revision
  const fields = {...(saved ? {...saved,value:activeTokenValue(saved,values)} : {id:defaultProjectColorId(),name:'',value:'#3167ab'}),...draft?.fields}
  const color = projectColorHex.test(fields.value) ? fields.value : '#808080'
  const picker = color.length===4 ? '#'+[...color.slice(1)].map(digit=>digit+digit).join('') : color
  const usages = projectColorUsage(), usage = usages.get(id) ?? 0
  const recovery = missingProjectColorDrafts(colors)
  return `<details class="block canvas-colors" ${projectColorsOpen?'open':''}>
    <summary id="project-color-summary">Project colors <span>${colors.length || ''}</span></summary>
    ${colorModeControls(modes,active)}
    ${otherDrafts?'<p class="muted">Switch modes to review unsaved colors in another mode.</p>':''}
    ${colors.length?`<div class="project-color-swatches" role="group" aria-label="Project color swatches">
      ${colors.map(item=>`<button type="button" data-action="project-color-pick:${escape(item.id)}"
        aria-label="${escape(item.name)}" aria-pressed="${id===item.id}"
        title="${escape(item.name)} · ${usages.get(item.id) ?? 0} linked paints"
        style="--token-color:${colorSwatch(activeTokenValue(item,values))}"></button>`).join('')}
    </div>`:''}
    <div class="project-color-token-row">
      <label class="project-color-field">Color<select id="project-color-token">
        <option value="">New color</option>
        ${colors.map(item=>`<option value="${escape(item.id)}" ${item.id===id?'selected':''}>${escape(item.name)}</option>`).join('')}
        ${missing?'<option disabled selected>Removed color</option>':''}
      </select></label>
      <button type="button" id="project-color-new" data-action="project-color-new">New</button>
    </div>
    <form id="project-color-form" data-mode="${escape(active)}" data-id="${escape(id)}" data-revision="${draft?.revision ?? doc.revision}">
      <div class="project-color-pair">
        <label class="project-color-field">ID<input id="project-color-id" name="tokenId" value="${escape(fields.id)}" spellcheck="false" ${id?'readonly':'required'}></label>
        <label class="project-color-field">Name<input id="project-color-name" name="name" value="${escape(fields.name)}" placeholder="Optional"></label>
      </div>
      <div class="project-color-value-row">
        <label class="project-color-field">Hex color<input type="text" id="project-color-value" name="value" value="${escape(fields.value)}" maxlength="7" spellcheck="false" required></label>
        <input type="color" id="project-color-picker" value="${picker}" aria-label="Pick project color">
      </div>
      ${saved ? `<p class="muted project-color-usage">${usage} linked ${usage===1?'paint':'paints'}.${usage?' Removing this color keeps the saved paint values.':''}</p>` : ''}
      <div class="project-color-actions">
        <button type="submit" id="project-color-save" ${missing || stale || saved&&!draft?'disabled':''}>${saved?'Save color':'Add color'}</button>
        ${saved?`<button type="button" id="project-color-remove" data-action="project-color-remove" title="Keeps each linked paint’s current color" ${draft?'disabled':''}>Remove</button>`:''}
        <button type="button" id="project-color-discard" data-action="project-color-discard" ${draft||missing?'':'hidden'}>Discard</button>
        ${stale&&!missing?'<button type="button" id="project-color-review" data-action="project-color-review">Review latest</button>':''}
      </div>
      ${stale&&saved?`<p class="muted" role="status">Saved color ${escape(saved.name)} ${escape(activeTokenValue(saved,values))}. Review before applying.</p>`:''}
      ${missing?'<p class="muted">This color was removed. Discard the draft before adding it again.</p>':''}
    </form>
    ${colors.length?projectColorBindingOptions(colors):''}
    <div class="project-color-actions project-color-import-entry"><button type="button" id="project-color-import" data-action="project-color-import">Import JSON…</button></div>
    ${colorExportPanel(colors.length>0)}
    ${recovery.colors.length || recovery.links.length ? '<button type="button" data-action="project-color-discard-missing">Discard unavailable drafts</button>' : ''}
    <p id="project-color-status" class="muted" role="status" ${projectColorError?'':'hidden'}>${escape(projectColorError)}</p>
  </details>`
}

function updateProjectColorDraft(input) {
  if (!input.closest('.canvas-colors')) return false
  if (input.id==='project-color-collection') {
    colorExportCollection=input.value
    if (!colorExportRequest) syncColorExport('')
    return true
  }
  if (busy || drag || mode !== 'canvas') {
    if (input.id==='project-color-mode') input.value=activeColorMode()
    return true
  }
  if (input.id==='project-color-mode') {
    if (input.value!==activeColorMode()) saveProjectMode({op:'use_color_mode',id:input.value},doc.revision)
    return true
  }
  if (input.form?.matches('#project-color-mode-form')) {
    const draft=colorModeDrafts.get(colorModeEditor)
    if (draft) {
      const field={modeId:'id',modeName:'name',from:'from'}[input.name]
      if (field) draft[field]=input.value
      $('#project-color-mode-save').disabled=draft.revision!==doc.revision ||
        !projectColorModes().some(item=>item.id===(colorModeEditor===''?draft.from:colorModeEditor))
    }
    return true
  }
  if (['project-color-token','project-color-layer','project-color-field'].includes(input.id)) {
    if (input.id==='project-color-token') projectColorPick=input.value
    if (input.id==='project-color-layer') projectColorLayer=input.value
    if (input.id==='project-color-field') projectColorField=input.value
    projectColorError=''
    panels()
    return true
  }
  const form = input.form
  if (form?.id==='project-color-form') {
    const {id,mode:colorMode,revision}=form.dataset, key=colorDraftKey(id,colorMode)
    const draft = projectColorDrafts.get(key) ?? {revision:Number(revision),fields:{}}
    if (input.id==='project-color-picker') {
      form.elements.value.value=input.value
      input=form.elements.value
    }
    if (!['tokenId','name','value'].includes(input.name)) return true
    draft.fields[input.name==='tokenId'?'id':input.name]=input.value
    projectColorDrafts.set(key,draft)
    $('#project-color-discard').hidden=false
    const remove=$('#project-color-remove')
    if(remove) remove.disabled=true
    $('#project-color-save').disabled=draft.revision!==doc.revision || Boolean(id&&!projectColors().some(token=>token.id===id))
    if(input.name==='value' && projectColorHex.test(input.value))
      $('#project-color-picker').value=input.value.length===4?'#'+[...input.value.slice(1)].map(ch=>ch+ch).join(''):input.value
  } else if (form?.id==='project-color-binding' && input.name==='token') {
    const {id,field,revision}=form.dataset,key=colorBindingKey(id,field)
    const draft=projectColorBindingDrafts.get(key) ?? {revision:Number(revision)}
    draft.token=input.value
    projectColorBindingDrafts.set(key,draft)
    $('#project-color-bind-discard').hidden=false
    $('#project-color-unbind').disabled=true
    $('#project-color-bind').disabled=!input.value || draft.revision!==doc.revision ||
      layers.get(id)?.[field+'_token']===input.value
  }
  projectColorError=''
  $('#project-color-status').hidden=true
  return true
}

async function applyProjectColor(form, remove = false) {
  if (mode!=='canvas' || busy || drag || !form) return
  const id=form.dataset.id, revision=Number(form.dataset.revision)
  if (revision!==doc.revision) return
  let change, draftKey
  const binding=form.getAttribute('id')==='project-color-binding'
  if (binding) {
    const field=form.dataset.field, layer=layers.get(id), token=form.elements.token.value
    if (!layer || lockedNodes.has(id) || (!remove && !projectColors().some(item=>item.id===token))) return
    draftKey=colorBindingKey(id,field)
    change=remove?{op:'unbind_color',id,field}:{op:'bind_color',id,field,token}
  } else {
    const colorMode=form.dataset.mode
    if (colorMode!==activeColorMode()) return
    draftKey=colorDraftKey(id,colorMode)
    const saved=projectColors().find(token=>token.id===id)
    if (id && !saved) return
    if (remove) change={op:'remove_color',id}
    else {
      const nextId=id||form.elements.namedItem('tokenId').value.trim(), value=form.elements.value.value.trim(), name=form.elements.name.value.trim()
      if (!projectColorId.test(nextId) || !projectColorHex.test(value) || !id && projectColors().some(token=>token.id===nextId)) {
        projectColorError='Use a unique ID beginning with a letter or underscore, and a hex color such as #3167ab.'
        panels()
        return
      }
      if (validateNodeAppearance({name})) {
        projectColorError='Use up to 512 UTF-8 bytes in the color name without control characters.'
        panels()
        return
      }
      change=id?{op:'set_color',id,...projectColorDrafts.get(draftKey)?.fields}:{op:'add_color',id:nextId,value,...(name?{name}:{})}
      if (change.value!==undefined) {
        change.value=value
        if (id) change.mode=colorMode
      }
      if (change.name!==undefined) change.name=name
    }
  }
  projectColorError=''
  if(await apply([change],revision,error=>{projectColorError=error})) {
    if(binding) projectColorBindingDrafts.delete(draftKey)
    else {
      projectColorDrafts.delete(draftKey)
      projectColorPick=remove?undefined:change.id
    }
  }
  if(mode==='canvas') panels()
}

function projectColorAction(action,value,control) {
  if(mode!=='canvas'||busy)return
  if(action==='project-color-import') {openPaletteImport();return}
  if(action==='project-color-export') {downloadProjectColors(value);return}
  if(action.startsWith('project-color-mode-')) {projectModeAction(action);return}
  const form=control.closest('form'), id=form?.dataset.id
  const draftKey=colorDraftKey(id,form?.dataset.mode)
  if(action==='project-color-pick'||action==='project-color-new') projectColorPick=action==='project-color-new'?'':value
  else if(action==='project-color-remove'||action==='project-color-unbind') {applyProjectColor(form,true);return}
  else if(action==='project-color-discard') {projectColorDrafts.delete(draftKey);if(!projectColors().some(token=>token.id===id)) projectColorPick=undefined}
  else if(action==='project-color-review') {
    const draft=projectColorDrafts.get(draftKey)
    if(draft) draft.revision=doc.revision
  } else if(action==='project-color-bind-review'||action==='project-color-bind-discard') {
    const key=colorBindingKey(id,form.dataset.field), draft=projectColorBindingDrafts.get(key)
    if(action==='project-color-bind-discard') projectColorBindingDrafts.delete(key)
    else if(draft) draft.revision=doc.revision
  } else if(action==='project-color-discard-missing') {
    const missing = missingProjectColorDrafts()
    for (const key of missing.links) projectColorBindingDrafts.delete(key)
    for (const key of missing.colors) projectColorDrafts.delete(key)
  }
  projectColorError=''
  panels()
  if(action==='project-color-new') $('#project-color-id')?.focus()
  if(action==='project-color-pick') $('#project-color-token')?.focus()
}

function boardInspector(board) {
  const boards = artboards(), index = boards.findIndex(item => item.id === board.id), last = boards.length - 1
  const draft = boardDrafts.get(board.id)
  const value = key => escape(draft?.fields[key] ?? board[key])
  const stale = draft && draft.revision !== doc.revision
  const field = (key, label, attrs = '') =>
    `<label class="field">${label}<input type="number" name="${key}" value="${value(key)}" ${attrs} required></label>`
  const size = `min="1" max="${maxArtboardSide}" step="any" inputmode="decimal"`
  const ordinal = (key, glyph, label, disabled) =>
    button(key, glyph, label).replace('<button ', disabled ? '<button disabled ' : '<button ')
  return `<div class="panelhead"><h3>Artboard</h3>${button('add-board', 'plus', 'Add artboard')}</div>
    ${projectColorsInspector()}
    ${prototypeEditor(board)}
    <section class="block board-editor">
      <div class="line board-editor-name">${icon('frame')}<strong>${escape(board.name)}</strong><span class="spacer"></span>
        ${button('lock-board', board.locked ? 'lock' : 'lock-open', board.locked ? 'Unlock artboard' : 'Lock artboard')}</div>
      <form data-board-form="${board.id}" data-revision="${draft?.revision ?? doc.revision}">
        <fieldset ${board.locked ? 'disabled' : ''}>
          <label class="field">Name<input name="name" value="${value('name')}" required></label>
          <div class="pair">${field('x', 'X', 'step="any"')}${field('y', 'Y', 'step="any"')}</div>
          <div class="pair">${field('width', 'Width', size)}${field('height', 'Height', size)}</div>
          <button type="submit" class="cta">Apply artboard</button>
        </fieldset>
      </form>
      <div class="board-draft" ${draft ? '' : 'hidden'}>
        ${stale ? `<p class="muted" role="status">The project changed while you were editing.</p>
          <p class="muted">Saved artboard: <strong>${escape(board.name)}</strong><br>
            X ${board.x} · Y ${board.y}<br>W ${board.width} · H ${board.height}</p>` : ''}
        <div class="line">
          ${stale ? '<button type="button" data-action="review-board">Review latest</button>' : ''}
          <button type="button" data-action="discard-board">Discard edits</button>
        </div>
      </div>
      <p class="muted">${board.locked ? 'Unlock the artboard to edit its frame.' : 'The frame sets the visible region and SVG export. Artwork stays in place.'}</p>
    </section>
    ${boardFitTools(board, Boolean(draft))}
    <section class="block board-order"><h3>Order</h3>
      <div class="line"><span class="muted">${index + 1} of ${last + 1}</span><span class="spacer"></span>
        ${ordinal('earlier-board', 'chevron-up', 'Move artboard earlier', board.locked || index <= 0)}
        ${ordinal('later-board', 'chevron-down', 'Move artboard later', board.locked || index < 0 || index === last)}</div>
      <button data-action="remove-board" class="remove-board" type="button" ${board.locked || last === 0 ? 'disabled' : ''}>
        ${icon('trash-2')}Remove artboard</button>
      ${last === 0 ? '<p class="muted">Keep at least one artboard.</p>' : ''}
    </section>`
}

function syncBoard() {
  const board = activeBoard()
  const select = $('#active-board')
  const boards = artboards()
  if (select.options.length !== boards.length || boards.some((item, index) => {
    const option = select.options[index]
    return option.value !== item.id || option.text !== item.name
  })) select.replaceChildren(...boards.map(item => new Option(item.name, item.id)))
  select.value = board.id
  $('#board-switcher').hidden = mode === 'sculpt' || mode === 'docs' || mode === 'audio' || mode === 'draw' && !doc.artboards
  $('#editor').classList.toggle('board-scoped', Boolean(doc.artboards))
  const suffix = doc.artboards ? '?board=' + encodeURIComponent(board.id) : ''
  const filename = doc.artboards ? project.filename.replace(/\.svg$/i, '') + '-' + board.id + '.svg' : project.filename
  for (const link of document.querySelectorAll('[data-board-export]')) {
    link.href = projectPrefix + '/export.svg' + suffix
    link.download = filename
    link.title = doc.artboards ? `Download ${board.name} as SVG` : 'Download SVG'
  }
  const masked = doc.layers.some(layer => Boolean(layer.raster?.mask))
  $('#photo-mask-export-note').hidden = !masked
  $('#photo-export-ora').disabled = masked || Boolean(oraDownload)
  const label = doc.artboards || mode === 'canvas' ? board.name : project.name
  $('.boardlabel span:first-child').textContent = label
  $('#art').setAttribute('aria-label', `${label} artboard`)
  updatePngSize()
}

const onionDefaults = {
  before: 2, after: 2, opacity: .35, tint: true, fade: true, outlines: false, keys_only: false,
  before_color: '#4285ff', after_color: '#16b877',
}
const onionSettingsKey = 'liris.onion.settings'
let onionEnabled = false, onionRequest, lastOnionStatus
let onionSettings = {...onionDefaults}

function onionControls() {
  return `<div class="onion-actions">
    <button type="button" id="onion-toggle" data-action="onion-toggle" aria-pressed="false"
      aria-label="Onion skin" aria-keyshortcuts="Alt+Shift+O" title="Onion skin (Alt+Shift+O)">${icon('onion-skin')}Onion skin</button>
    <button type="button" id="onion-settings" popovertarget="onion-options" aria-haspopup="dialog"
      aria-label="Onion skin options" title="Onion skin options">${icon('chevron-down')}</button>
    <section id="onion-options" popover role="dialog" aria-labelledby="onion-heading">
      <h2 id="onion-heading">Onion skin</h2>
      <p class="muted">Compare nearby frames while paused. Layer toggles control which artwork appears in the preview.</p>
      <fieldset class="onion-form">
        <legend class="visually-hidden">Ghost frames</legend>
        <div class="onion-neighbors">
          <label><span><i class="onion-swatch past"></i>Before</span><input id="onion-before" name="before" type="number" min="0" max="12" step="1" value="2" required></label>
          <label><span><i class="onion-swatch future"></i>After</span><input id="onion-after" name="after" type="number" min="0" max="12" step="1" value="2" required></label>
        </div>
        <label class="onion-opacity" for="onion-opacity">Opacity <output id="onion-opacity-value" for="onion-opacity">35%</output></label>
        <input id="onion-opacity" name="opacity" type="range" min="0" max="100" value="35">
        <div class="onion-checks">
          <label><input id="onion-tint" name="tint" type="checkbox" checked> Tint</label>
          <label><input id="onion-fade" name="fade" type="checkbox" checked> Fade</label>
          <label><input id="onion-outlines" name="outlines" type="checkbox"> Outlines</label>
          <label><input id="onion-keys-only" name="keys_only" type="checkbox"> Keyframes only</label>
        </div>
        <div class="onion-colors" id="onion-colors">
          <label>Past color <input id="onion-before-color" name="before_color" type="color" value="#4285ff"></label>
          <label>Future color <input id="onion-after-color" name="after_color" type="color" value="#16b877"></label>
        </div>
      </fieldset>
      <button type="button" id="onion-solo-layer" data-action="onion-solo">Solo selected layer</button>
      <p id="onion-status" class="muted" role="status" hidden></p>
      <button type="button" id="onion-retry" data-action="onion-retry" hidden>Retry preview</button>
    </section>
  </div>`
}

function onionLayerEligible(layer) {
  if (!layer || layer.locked) return false
  for (let parent = parents.get(layer.id); parent; parent = parents.get(parent)) {
    if (groups.get(parent)?.locked) return false
  }
  return true
}

function onionLayerButton(layer) {
  const name = escape(title(layer)), eligible = onionLayerEligible(layer)
  const hint = eligible ? 'Alt-click to solo or restore all.' : 'Locked artwork is excluded.'
  return `<button type="button" class="icon onion-layer" data-action="onion-layer:${escape(layer.id)}"
    aria-label="Onion skin for ${name}" aria-pressed="${eligible && layer.onion !== false}" aria-description="${hint}"
    title="Onion skin for ${name}. ${hint}" ${eligible ? '' : 'disabled'}>${icon(eligible ? 'onion-skin' : 'lock')}</button>`
}

function validOnionRange(settings) {
  return ['before', 'after'].every(key => Number.isInteger(settings[key]) && settings[key] >= 0 && settings[key] <= 12)
    && settings.before + settings.after > 0
}

function loadOnionSettings() {
  try {
    const data = JSON.parse(localStorage.getItem(onionSettingsKey))
    if (!data || !validOnionRange(data)) return
    for (const [key, fallback] of Object.entries(onionDefaults)) {
      const value = data[key]
      if (typeof value !== typeof fallback) continue
      if (key.endsWith('_color') && !/^#[0-9a-f]{6}$/i.test(value)) continue
      if (key === 'opacity' && (!Number.isFinite(value) || value < 0 || value > 1)) continue
      onionSettings[key] = value
    }
  } catch { /* Browser settings are optional. */ }
}

function updateOnionControls() {
  const working = mode === 'video' && Boolean(doc?.timeline)
  $('#draw-open-onion').hidden = !(mode === 'draw' && doc?.timeline)
  const toggle = $('#onion-toggle')
  toggle.setAttribute('aria-pressed', String(onionEnabled))
  toggle.disabled = !working
  for (const [key, value] of Object.entries(onionSettings)) {
    const input = $('#onion-options [name="' + key + '"]')
    if (input.type === 'checkbox') input.checked = value
    else if (!(Number.isNaN(value) && input.validity.badInput)) {
      const display = key === 'opacity' ? Math.round(value * 100) : Number.isNaN(value) ? '' : value
      if (input.value !== String(display)) input.value = display
    }
  }
  $('#onion-opacity-value').textContent = `${Math.round(onionSettings.opacity * 100)}%`
  for (const side of ['before', 'after']) {
    $('#onion-options').style.setProperty('--onion-' + side, onionSettings[side + '_color'])
    $('#onion-' + side + '-color').disabled = !onionSettings.tint
  }
  syncOnionSolo()
}

function syncOnionSolo() {
  const button = $('#onion-solo-layer')
  const layer = doc && videoLayer()
  button.disabled = !onionLayerEligible(layer)
  const alone = layer && onionLayerEligible(layer) && layer.onion !== false
    && !doc.layers.some(item => item.id !== layer.id && onionLayerEligible(item) && item.onion !== false)
  button.textContent = alone ? 'Restore all layers' : 'Solo selected layer'
  if (layer) button.title = `${button.textContent} · ${title(layer)}`
  else button.removeAttribute('title')
}

function toggleOnion() {
  if (!doc?.timeline || !['draw', 'video'].includes(mode) || drag || busy) return
  if (mode === 'draw') {
    onionEnabled = true
    changeView('video', activeBoard().id, 'pushState')
    $('#onion-toggle').focus({preventScroll: true})
  } else {
    onionEnabled = !onionEnabled
    panels()
    syncOnionPreview()
  }
}

function editOnionLayer(id, solo) {
  if (mode !== 'video' || !doc.timeline || busy || drag || !onionLayerEligible(layers.get(id))) return
  apply([{op: 'set_onion', id, ...(solo ? {solo: true} : {})}], doc.revision)
}

function onionStatus(message = '', error = false) {
  if (lastOnionStatus?.message === message && lastOnionStatus.error === error) return
  lastOnionStatus = {message, error}
  const status = $('#onion-status')
  if (status.textContent !== message) status.textContent = message
  status.hidden = !message
  status.classList.toggle('error', error)
  $('#onion-retry').hidden = !error
  $('#onion-settings').classList.toggle('onion-error', error)
}

function clearOnionPreview() {
  if (!onionRequest) return
  const previous = onionRequest
  onionRequest = null
  clearTimeout(previous.timer)
  previous.controller.abort()
  const overlay = $('#onion-overlay')
  overlay.hidden = true
  overlay.removeAttribute('src')
  if (previous.url) URL.revokeObjectURL(previous.url)
}

function syncOnionPreview() {
  const showing = onionEnabled && mode === 'video' && doc?.timeline && !document.hidden
  const problem = !showing ? '' : playback ? 'Onion skin appears when playback is paused.'
    : !validOnionRange(onionSettings) ? 'Enter 0–12 frames on each side, with at least one side above zero.' : ''
  if (!showing || playback || problem) {
    clearOnionPreview()
    onionStatus(problem)
    return
  }
  const query = new URLSearchParams({revision: doc.revision, board: activeBoard().id, frame: videoFrame,
    overlay_only: true, ...onionSettings})
  const endpoint = projectPrefix + '/onion.png?' + query
  if (onionRequest?.endpoint === endpoint) return
  clearOnionPreview()
  const next = {endpoint, controller: new AbortController()}
  onionRequest = next
  onionStatus('Loading onion skin…')
  next.timer = setTimeout(() => readOnionPreview(next), 110)
}

async function readOnionPreview(current) {
  const {signal} = current.controller
  const stillCurrent = () => onionRequest === current && !signal.aborted
  const overlay = $('#onion-overlay')
  try {
    const response = await fetch(current.endpoint, {cache: 'no-store', signal})
    if (!stillCurrent()) return
    if (response.status === 409) {
      onionStatus('The project changed. Review the latest saved revision or retry the preview.', true)
      refresh()
      return
    }
    if (!response.ok) await jsonReply(response)
    const blob = await response.blob()
    if (!stillCurrent()) return
    if (!await validImageExport(blob, 'still')) throw new Error('Studio did not receive an onion skin PNG.')
    if (!stillCurrent()) return
    current.url = URL.createObjectURL(blob)
    overlay.src = current.url
    await overlay.decode()
    if (!stillCurrent()) return
    overlay.hidden = false
    onionStatus()
  } catch (error) {
    if (!stillCurrent()) return
    overlay.hidden = true
    overlay.removeAttribute('src')
    if (current.url) { URL.revokeObjectURL(current.url); current.url = null }
    onionStatus(error.message || 'Could not render the onion skin.', true)
  }
}

function setupOnionPreview() {
  loadOnionSettings()
  updateOnionControls()
  $('#onion-options').addEventListener('input', event => {
    const input = event.target, key = input.name
    if (!Object.hasOwn(onionSettings, key)) return
    onionSettings[key] = input.type === 'checkbox' ? input.checked
      : input.type === 'color' ? input.value : key === 'opacity' ? input.valueAsNumber / 100 : input.valueAsNumber
    if (validOnionRange(onionSettings)) {
      try { localStorage.setItem(onionSettingsKey, JSON.stringify(onionSettings)) } catch { /* Optional. */ }
    }
    updateOnionControls()
    syncOnionPreview()
  })
  document.addEventListener('visibilitychange', () => syncOnionPreview())
  window.addEventListener('pagehide', clearOnionPreview)
  window.addEventListener('pageshow', () => syncOnionPreview())
}

function videoTransport() {
  return `<section id="video-transport" aria-label="Timeline transport" hidden>
    <div id="video-empty-timeline" hidden>
      <div>
        <h2>Start a video timeline</h2>
        <p class="muted">Open a movie or timeline as a new project, or create a timeline here.</p>
      </div>
      <div class="video-empty-actions">
        <button type="button" class="cta" id="video-empty-open-mov" data-action="video-open-mov">${icon('folder-open')}Open MOV…</button>
        <button type="button" id="video-empty-open-timeline" data-action="video-open-timeline">Open timeline ZIP…</button>
        <button type="button" data-action="video-settings">Create timeline…</button>
      </div>
    </div>
    <div id="video-import-status" class="muted" role="status" hidden></div>
    <div class="video-transport-main">
      <div class="video-playback">
        ${button('video-start', 'arrow-left', 'First frame')}
        ${button('video-previous', 'chevron-left', 'Previous keyframe')}
        ${button('video-play', 'play', 'Play')}
        ${button('video-next', 'chevron-right', 'Next keyframe')}
        ${button('video-end', 'arrow-right', 'Last frame')}
      </div>
      <label class="video-frame-entry">Frame <input id="video-frame" type="number" min="0" max="0" step="1" value="0"></label>
      <output id="video-time" aria-label="Frame time"></output>
      <span class="spacer"></span><span id="video-key-count" class="muted"></span>
      ${button('video-settings', 'settings-2', 'Timeline settings')}
    </div>
    <div class="video-sound-row">
      <div class="video-sound-preview">
        <button type="button" data-action="video-mute" aria-label="Mute preview audio" aria-pressed="false">${icon('waves')}Sound</button>
        <span id="video-sound-status" class="muted" role="status"></span>
        <button type="button" id="video-wav-settings" popovertarget="video-wav-export" aria-haspopup="dialog"
          aria-label="Export Video WAV">${icon('download')}Export WAV</button>
        ${onionControls()}
      </div>
      <div class="video-media-actions">
        <button type="button" id="video-open-mov" data-action="video-open-mov" title="${movImportScope}" aria-description="${movImportScope}">${icon('folder-open')}Open MOV…</button>
        <button type="button" id="video-open-timeline" data-action="video-open-timeline">Open timeline ZIP…</button>
        <button type="button" id="video-place-mov" data-action="video-place-mov-open" title="Place a MOV on the current timeline">${icon('plus')}Place MOV…</button>
        <button type="button" data-action="video-sequence-open" aria-label="Place PNG sequence">${icon('file-image')}Place PNGs</button>
      </div>
    </div>
    <section id="video-wav-export" class="video-wav" popover role="dialog" aria-labelledby="video-wav-title">
      <h2 id="video-wav-title">Export Video WAV</h2>
      <p class="muted">Bounce the saved mix over an inclusive frame range.</p>
      <form id="video-wav-form">
        <div class="apng-range">
          <label for="video-wav-from">First frame</label><label for="video-wav-to">Last frame</label>
          <input id="video-wav-from" type="number" min="0" step="1" value="0" required autofocus>
          <input id="video-wav-to" type="number" min="0" step="1" value="0" required>
        </div>
        ${wavDepthField('video-wav-depth')}
        <output id="video-wav-info"></output>
        <p id="video-wav-limit" class="png-warning" role="status" hidden></p>
        <p id="video-wav-error" class="png-warning" role="alert" hidden></p>
        <p id="video-wav-status" class="muted" role="status" hidden></p>
        <div class="png-actions">
          <button id="video-wav-download" type="submit" class="cta">${icon('download')}Download WAV</button>
          <button id="video-wav-cancel" type="button" hidden>Cancel export</button>
        </div>
      </form>
    </section>
    ${videoSequenceDialog()}
    ${moviePlacementDialog()}
    ${videoCutDialog()}
    <div id="video-span-row" hidden>
      <button type="button" id="video-span-shortcut" data-action="video-span-controls" aria-label="Edit selected layer timing">
        ${icon('clock-3')}Layer timing <strong id="video-span-details"></strong>
      </button>
      <div id="video-span-track" role="img"><span></span></div>
    </div>
    ${videoLanesPanel()}
    <div class="video-rail">
      <input id="video-scrub" aria-label="Scrub timeline" type="range" min="0" max="0" step="1" value="0">
      <div id="video-markers" aria-label="Layer keyframes"></div>
    </div>
  </section>`
}

const videoLanes = {projection: null, read: null, failed: null, items: new Map(), selection: null, frame: null, initialized: false}

function videoLanesPanel() {
  return `<details id="video-lanes-view" hidden>
    <summary id="video-lanes-summary"><strong>Timeline lanes</strong><span id="video-lanes-count"></span></summary>
    <label class="video-lanes-zoom-control" for="video-lanes-zoom">Zoom<select id="video-lanes-zoom">
      <option value="1">Fit</option><option value="4">4×</option><option value="16">16×</option>
    </select></label>
    <div class="video-lanes-tools" id="video-lanes-tools" hidden>
      <p id="video-lanes-status" role="status" hidden></p>
      <button type="button" id="video-lanes-retry" hidden>Retry</button>
    </div>
    <div id="video-lanes-scroll" role="group" aria-label="Picture and sound timeline lanes" hidden>
      <div id="video-lanes-grid">
        <div id="video-lanes-ruler" class="video-lane-row">
          <span class="video-lane-name">Frame</span>
          <div class="video-lane-track" data-video-lane-track>
            <div id="video-lanes-ticks" aria-hidden="true"></div>
            <span data-video-lane-playhead aria-hidden="true"></span>
          </div>
        </div>
        <div id="video-lanes-grid-lines" aria-hidden="true"></div>
        <div id="video-lanes-rows"></div>
      </div>
    </div>
    <p id="video-lanes-gesture-status" role="status"></p>
  </details>`
}

function stopVideoLanesRead() {
  videoLanes.read?.controller.abort()
  videoLanes.read = null
}

function videoLanesStatus(message, error = false) {
  const status = $('#video-lanes-status')
  if (status.textContent !== message) status.textContent = message
  status.hidden = !message
  status.classList.toggle('error', error)
  $('#video-lanes-tools').hidden = !message && $('#video-lanes-retry').hidden
}

function videoLaneClipName(kind, id) {
  if (kind === 'video') return layers.has(id) ? title(layers.get(id)) : id
  const clip = audioClips().find(clip => clip.id === id)
  return clip ? audioName(clip) : id
}

function videoLanePosition(frame, frames) {
  return 100 * frame / frames
}

function renderVideoLaneTicks(frames) {
  const zoom = Number($('#video-lanes-zoom').value) || 1
  $('#video-lanes-grid').style.width = `${zoom * 100}%`
  const last = frames - 1
  const width = $('#video-lanes-ruler .video-lane-track').clientWidth || 240
  const labelWidth = last.toLocaleString().length * 6 + 12
  const count = Math.min(last, 4 * zoom, Math.max(1, Math.floor(width / (labelWidth * 1.7))))
  const ticks = last ? Array.from({length: count + 1}, (_, index) => Math.round(index * last / count)) : [0]
  const positions = ticks.map(frame => videoLanePosition(frame, frames))
  $('#video-lanes-ticks').innerHTML = ticks.map((frame, index) => `<span
    class="video-lane-tick${index === 0 ? ' first' : index === ticks.length - 1 ? ' last' : ''}"
    style="left:${positions[index]}%">${frame.toLocaleString()}</span>`).join('')
  $('#video-lanes-grid-lines').innerHTML = positions.map(position => `<span style="left:${position}%"></span>`).join('')
}

function renderVideoLanes(projection) {
  const {video, audio, frames} = projection
  const scroll = $('#video-lanes-scroll'), focused = document.activeElement?.closest('[data-video-lane-id]')
  const focusKey = focused && `${focused.dataset.videoLaneKind}:${focused.dataset.videoLaneId}`
  videoLanes.items.clear()
  videoLanes.selection = null
  const sections = [['video', 'V', video], ['audio', 'A', audio]]
  let outside = 0
  $('#video-lanes-rows').innerHTML = sections.map(([kind, prefix, items]) => {
    const rows = new Map()
    for (const item of items) {
      const start = Math.max(0, item.start), end = Math.min(frames, item.end)
      if (end <= start) { outside++; continue }
      if (!rows.has(item.lane)) rows.set(item.lane, [])
      rows.get(item.lane).push({...item, start, end, kind})
    }
    return [...rows].sort(([a], [b]) => kind === 'video' ? b - a : a - b).map(([lane, clips]) => {
      const label = prefix + lane
      return `<div class="video-lane-row video-lane-row-${kind}" data-video-lane="${label}" role="group"
        aria-label="${kind === 'video' ? 'Video' : 'Audio'} lane ${lane}">
        <span class="video-lane-name" aria-hidden="true">${label}</span>
        <div class="video-lane-track" data-video-lane-track>
          ${clips.map(item => {
            const {id, start, end, linked_layer, locked, muted, visible} = item
            const name = videoLaneClipName(kind, id)
            const linked = linked_layer ? `Linked to ${videoLaneClipName('video', linked_layer)}` : ''
            const range = videoSpanLabel({start, end})
            const source = Number.isInteger(item.source_in) && Number.isInteger(item.source_out)
              ? `Source ${videoSpanLabel({start:item.source_in, end:item.source_out}).toLowerCase()}` : ''
            const description = [name, label, range, source, linked, locked ? 'Locked' : '',
              muted ? 'Muted' : '', visible === false ? 'Hidden' : ''].filter(Boolean).join(' · ')
            videoLanes.items.set(`${kind}:${id}`, item)
            const canEdit = kind === 'video' && !locked && !linkedAudioForLayer(id)?.locked
            return `<button type="button" class="video-lane-clip${linked_layer ? ' linked' : ''}${muted || visible === false ? ' subdued' : ''}"
              data-video-lane-kind="${kind}" data-video-lane-id="${escape(id)}"
              ${canEdit ? 'data-video-span-editable aria-description="Drag the clip to move it, or an edge to trim. Use Layer timing for keyboard edits."' : ''}
              aria-label="${escape(description)}" title="${escape(description)}"
              style="--clip-start:${videoLanePosition(start, frames)}%;--clip-width:${videoLanePosition(end - start, frames)}%">
              ${canEdit ? '<span data-video-span-grip="start" aria-hidden="true"></span>' : ''}
              <span class="video-lane-clip-name">${escape(name)}</span>
              ${canEdit ? '<span data-video-span-grip="end" aria-hidden="true"></span>' : ''}
            </button>`
          }).join('')}
        </div>
      </div>`
    }).join('')
  }).join('')
  const count = sections.map(([kind, , items]) => items.length
    ? `${items.length} ${kind}` : '').filter(Boolean).join(' · ')
  $('#video-lanes-count').textContent = count
  videoLanes.outside = outside
  scroll.hidden = !videoLanes.items.size
  renderVideoLaneTicks(frames)
  if (focusKey) {
    const exact = [...scroll.querySelectorAll('[data-video-lane-id]')].find(node =>
      `${node.dataset.videoLaneKind}:${node.dataset.videoLaneId}` === focusKey)
    const nextFocus = exact || $('#video-lanes-summary')
    nextFocus?.focus({preventScroll: true})
  }
}

function syncVideoLaneSelection() {
  const id = videoLayer()?.id || ''
  if (videoLanes.selection === id) return
  videoLanes.selection = id
  for (const button of $('#video-lanes-rows').querySelectorAll('[data-video-lane-id]')) {
    const {videoLaneKind: kind, videoLaneId: clip} = button.dataset
    const item = videoLanes.items.get(`${kind}:${clip}`)
    const current = Boolean(id && (kind === 'video' ? clip === id : item?.linked_layer === id))
    if (current) button.setAttribute('aria-current', 'true')
    else button.removeAttribute('aria-current')
  }
}

function syncVideoLanePlayhead(reveal = false) {
  const frames = videoLanes.projection?.frames
  if (!frames || !reveal && videoLanes.frame === videoFrame) return
  videoLanes.frame = videoFrame
  const position = videoLanePosition(Math.min(videoFrame, frames - 1), frames)
  const grid = $('#video-lanes-grid'), scroll = $('#video-lanes-scroll')
  grid.style.setProperty('--lane-playhead', `${position}%`)
  $('[data-video-lane-playhead]').dataset.frame = videoFrame
  if (scroll.scrollWidth > scroll.clientWidth) {
    const label = $('#video-lanes-ruler .video-lane-name').offsetWidth
    const x = label + grid.querySelector('.video-lane-track').offsetWidth * position / 100
    if (x < scroll.scrollLeft + label || x > scroll.scrollLeft + scroll.clientWidth - 3) {
      scroll.scrollLeft = Math.max(0, x - label - (scroll.clientWidth - label) / 2)
    }
  }
}

async function readVideoLanes(revision) {
  stopVideoLanesRead()
  const controller = new AbortController()
  const request = {revision, controller}
  videoLanes.read = request
  try {
    const response = await fetch(projectPrefix + '/video-lanes?' + new URLSearchParams({revision}),
      {signal: controller.signal, cache: 'no-store'})
    const projection = await jsonReply(response)
    if (videoLanes.read !== request || controller.signal.aborted || mode !== 'video' || !$('#video-lanes-view').open) return
    if (revision !== doc.revision) return
    if (projection.revision !== doc.revision) {
      videoLanes.failed = {revision, message: 'Waiting for the latest saved timeline.'}
      return
    }
    renderVideoLanes(projection)
    videoLanes.projection = projection
    videoLanes.frame = null
  } catch (error) {
    if (videoLanes.read === request && !controller.signal.aborted && doc.revision === revision) {
      videoLanes.failed = {revision, message: error.message || 'Could not load timeline lanes.'}
    }
  } finally {
    if (videoLanes.read === request) {
      videoLanes.read = null
      syncVideoLanes()
    }
  }
}

function syncVideoLanes() {
  const panel = $('#video-lanes-view')
  const available = mode === 'video' && Boolean(doc?.timeline)
  panel.hidden = !available
  if (available && !videoLanes.initialized) {
    videoLanes.initialized = true
    panel.open = !matchMedia('(max-height: 500px)').matches
  }
  if (!available || !panel.open) { endVideoSpanGesture(); stopVideoLanesRead(); return }
  if (videoSpanGesture && !videoSpanGestureCurrent(videoSpanGesture)) {
    endVideoSpanGesture('The timeline changed. Try the timing edit again.', true)
  }
  const revision = doc.revision
  const fresh = videoLanes.projection?.revision === revision
  const failed = videoLanes.failed?.revision === revision ? videoLanes.failed : null
  panel.toggleAttribute('data-stale', !fresh)
  $('#video-lanes-retry').hidden = !failed
  if (!fresh && !failed && videoLanes.read?.revision !== revision) readVideoLanes(revision)
  if (!fresh) {
    videoLanesStatus(failed ? failed.message : 'Loading saved timeline…', Boolean(failed))
    return
  }
  const count = videoLanes.items.size, outside = videoLanes.outside
  videoLanesStatus(outside ? `${outside} ${outside === 1 ? 'clip is' : 'clips are'} outside the timeline.`
    : count ? '' : 'Timed picture layers and audio clips will appear here.')
  syncVideoLaneSelection()
  syncVideoLanePlayhead()
}

function videoLanePointerFrame(event, track, frames) {
  const rect = track.getBoundingClientRect()
  if (!(rect.width > 0)) return videoFrame
  return Math.max(0, Math.min(frames - 1, Math.floor((event.clientX - rect.left) * frames / rect.width)))
}

async function activateVideoLane(event) {
  if (suppressVideoLaneClick && event.detail) { suppressVideoLaneClick = false; return }
  videoSpanGestureStatus()
  const track = event.target.closest('[data-video-lane-track]'), projection = videoLanes.projection
  if (!track || mode !== 'video' || !doc.timeline || busy || drag || projection?.revision !== doc.revision) return
  const clip = event.target.closest('[data-video-lane-id]')
  if (!clip) {
    seekVideo(videoLanePointerFrame(event, track, projection.frames))
    return
  }
  const {videoLaneKind: kind, videoLaneId: id} = clip.dataset
  const item = videoLanes.items.get(`${kind}:${id}`)
  if (!item) return
  const frame = event.detail ? Math.max(item.start, Math.min(item.end - 1,
    videoLanePointerFrame(event, track, projection.frames))) : item.start
  const layer = kind === 'video' ? id : item.linked_layer
  if (!layer) { seekVideo(frame); return }
  if (!layers.has(layer)) return
  if (doc.selection !== layer) {
    stopVideo(false)
    if (!await apply([{op: 'select', id: layer}], projection.revision)) return
    if (mode !== 'video' || doc.selection !== layer || doc.revision !== projection.revision + 1) return
  }
  if (focusedGroup) {
    focusedGroup = null
    panels()
  }
  seekVideo(frame)
  syncVideoLaneSelection()
}

let videoSpanGesture, suppressVideoLaneClick = false

function videoSpanGestureStatus(message = '', error = false) {
  const output = $('#video-lanes-gesture-status')
  output.textContent = message
  output.classList.toggle('error', error)
}

function videoSpanGestureProblem(id) {
  const layer = layers.get(id)
  const audio = linkedAudioForLayer(id)
  if (!layer || lockedNodes.has(id)) return 'Unlock this picture layer to edit its timing.'
  if (audio?.locked) return 'Unlock the linked audio clip to edit this layer’s timing.'
  if (videoSpanDrafts.has(id) || videoSpanHasKeyDraft(layer)) {
    return 'Save or discard this layer’s timing or keyframe draft first.'
  }
  if (audio && clipHasDraft(audio)) return 'Save or discard this linked clip’s Audio draft first.'
  return ''
}

function videoSpanGestureCurrent(gesture) {
  return videoSpanGesture === gesture && mode === 'video' && $('#video-lanes-view').open
    && gesture.clip.isConnected && doc.revision === gesture.revision
    && videoLanes.projection?.revision === gesture.revision && !busy && !drag
}

function stopVideoSpanPreview(gesture) {
  clearTimeout(gesture.timer)
  gesture.timer = null
  gesture.controller?.abort()
  gesture.controller = null
}

function endVideoSpanGesture(message = '', error = false) {
  const gesture = videoSpanGesture
  if (!gesture) return
  videoSpanGesture = null
  stopVideoSpanPreview(gesture)
  gesture.clip.classList.remove('gesture-origin')
  gesture.audioClip?.classList.remove('gesture-origin')
  gesture.picturePreview?.remove()
  gesture.audioPreview?.remove()
  $('#video-lanes-view').removeAttribute('data-span-gesture')
  if (gesture.clip.hasPointerCapture(gesture.pointer)) gesture.clip.releasePointerCapture(gesture.pointer)
  if (gesture.active || message) videoSpanGestureStatus(message, error)
}

function startVideoSpanGesture(event) {
  if (!event.isPrimary || event.button !== 0) return
  suppressVideoLaneClick = false
  if (videoSpanGesture?.released) endVideoSpanGesture('Timing preview canceled.')
  const clip = event.target.closest('[data-video-lane-kind="video"]')
  const projection = videoLanes.projection
  if (!clip || videoSpanGesture || busy || drag || projection?.revision !== doc.revision) return
  const item = videoLanes.items.get('video:' + clip.dataset.videoLaneId)
  const track = clip.closest('[data-video-lane-track]')
  if (!item || !(track.clientWidth > 0)) return
  const grip = event.target.closest('[data-video-span-grip]')?.dataset.videoSpanGrip
  const audio = projection.audio.find(entry => entry.linked_layer === item.id)
  const audioClip = audio && $('#video-lanes-rows').querySelector(
    `[data-video-lane-kind="audio"][data-video-lane-id="${CSS.escape(audio.id)}"]`)
  videoSpanGesture = {
    clip, track, audioClip, item, grip, pointer: event.pointerId, startX: event.clientX, startY: event.clientY,
    revision: projection.revision, frames: projection.frames, width: track.clientWidth, delta: 0,
  }
}

function paintVideoSpanGesture(gesture, state) {
  const {start, end} = gesture.position
  const left = Math.max(0, Math.min(gesture.frames - 1, Math.min(start, end)))
  const right = Math.min(gesture.frames, Math.max(left + 1, Math.max(start, end)))
  for (const preview of [gesture.picturePreview, gesture.audioPreview]) {
    if (!preview) continue
    preview.dataset.state = state
    preview.style.left = `${videoLanePosition(left, gesture.frames)}%`
    preview.style.width = `${videoLanePosition(right - left, gesture.frames)}%`
  }
}

function addVideoSpanPreview(track, kind) {
  const preview = document.createElement('span')
  preview.dataset.videoSpanPreview = kind
  preview.setAttribute('aria-hidden', 'true')
  track.append(preview)
  return preview
}

function updateVideoSpanGesture(event) {
  const gesture = videoSpanGesture
  if (!gesture || gesture.pointer !== event.pointerId || gesture.released) return
  const dx = event.clientX - gesture.startX, dy = event.clientY - gesture.startY
  if (!gesture.active) {
    if (Math.abs(dy) >= 6 && Math.abs(dy) >= Math.abs(dx)) { endVideoSpanGesture(); return }
    if (Math.abs(dx) < 5 || Math.abs(dx) < Math.abs(dy) * 1.2) return
    suppressVideoLaneClick = true
    if (!videoSpanGestureCurrent(gesture)) { endVideoSpanGesture('The timeline changed. Try the timing edit again.', true); return }
    const problem = videoSpanGestureProblem(gesture.item.id)
    if (problem) { endVideoSpanGesture(problem, true); return }
    stopVideo()
    gesture.active = true
    gesture.clip.setPointerCapture(event.pointerId)
    gesture.clip.classList.add('gesture-origin')
    gesture.audioClip?.classList.add('gesture-origin')
    $('#video-lanes-view').dataset.spanGesture = gesture.grip ? 'trim' : 'move'
    gesture.picturePreview = addVideoSpanPreview(gesture.track, 'video')
    const audioTrack = gesture.audioClip?.closest('[data-video-lane-track]')
    if (audioTrack) gesture.audioPreview = addVideoSpanPreview(audioTrack, 'audio')
    gesture.position = {start: gesture.item.start, end: gesture.item.end}
    paintVideoSpanGesture(gesture, 'pending')
    videoSpanGestureStatus('Drag to choose a timing change.')
  }
  if (!videoSpanGestureCurrent(gesture) || gesture.track.clientWidth !== gesture.width) {
    endVideoSpanGesture('The timeline changed. Try the timing edit again.', true)
    return
  }
  event.preventDefault()
  const delta = Math.round(dx * gesture.frames / gesture.width)
  if (delta === gesture.delta) return
  stopVideoSpanPreview(gesture)
  gesture.delta = delta
  gesture.approved = null
  gesture.error = ''
  const {id, start, end} = gesture.item
  const nextStart = gesture.grip === 'end' ? start : start + delta
  const nextEnd = gesture.grip === 'start' ? end : end + delta
  gesture.position = {start: nextStart, end: nextEnd}
  gesture.change = !delta ? null : gesture.grip ? {op: 'set_span', id, start: nextStart, end: nextEnd}
    : {op: 'move_span', id, start: nextStart}
  if (nextStart < 0 || nextEnd > gesture.frames || nextEnd <= nextStart) {
    gesture.error = 'Keep the clip inside the timeline and at least one frame long.'
    paintVideoSpanGesture(gesture, 'invalid')
    videoSpanGestureStatus(gesture.error, true)
    return
  }
  paintVideoSpanGesture(gesture, 'pending')
  if (!gesture.change) { videoSpanGestureStatus('No timing change.'); return }
  videoSpanGestureStatus(`Checking ${videoSpanLabel(gesture.position).toLowerCase()}…`)
  gesture.timer = setTimeout(() => previewVideoSpanGesture(gesture), 55)
}

async function previewVideoSpanGesture(gesture) {
  gesture.timer = null
  if (!videoSpanGestureCurrent(gesture)) return
  const change = gesture.change
  const controller = new AbortController()
  gesture.controller = controller
  try {
    const response = await fetch(projectPrefix + '/preview-edit', {
      method: 'POST', headers: {'Content-Type': 'application/json'}, signal: controller.signal,
      body: JSON.stringify({revision: gesture.revision, change}),
    })
    const result = await jsonReply(response)
    if (!videoSpanGestureCurrent(gesture) || controller.signal.aborted || gesture.change !== change) return
    const layer = result.layers?.find(layer => layer.id === change.id)
    const {start, end} = gesture.position
    if (result.revision !== gesture.revision || result.op !== change.op
      || layer?.before?.start !== gesture.item.start || layer.before.end !== gesture.item.end
      || layer.after?.start !== start || layer.after.end !== end) {
      throw new Error('The timing preview no longer matches this edit.')
    }
    gesture.approved = change
    paintVideoSpanGesture(gesture, 'valid')
    const range = videoSpanLabel(gesture.position)
    const audio = result.audio?.length ? ' · Linked audio follows' : ''
    const shift = layer.key_shift
    const keys = shift && layers.get(change.id)?.keyframes?.length
      ? ` · Keys ${signedVideoCut(shift)} ${Math.abs(shift) === 1 ? 'frame' : 'frames'}` : ''
    videoSpanGestureStatus(`${range}${audio}${keys}`)
    if (gesture.released) commitVideoSpanGesture(gesture)
  } catch (error) {
    if (controller.signal.aborted || !videoSpanGestureCurrent(gesture) || gesture.change !== change) return
    gesture.error = error.message || 'Could not preview this edit.'
    paintVideoSpanGesture(gesture, 'invalid')
    if (gesture.released || /revision conflict/i.test(gesture.error)) endVideoSpanGesture(gesture.error, true)
    else videoSpanGestureStatus(gesture.error, true)
  } finally {
    if (gesture.controller === controller) gesture.controller = null
  }
}

function releaseVideoSpanGesture(event) {
  const gesture = videoSpanGesture
  if (!gesture || event.pointerId !== gesture.pointer) return
  if (!gesture.active) { endVideoSpanGesture(); return }
  updateVideoSpanGesture(event)
  if (gesture !== videoSpanGesture) return
  gesture.released = true
  if (gesture.error || !gesture.change) {
    endVideoSpanGesture(gesture.error || 'No timing change.', Boolean(gesture.error))
    return
  }
  if (gesture.approved === gesture.change) { commitVideoSpanGesture(gesture); return }
  if (gesture.controller) return
  clearTimeout(gesture.timer)
  previewVideoSpanGesture(gesture)
}

async function commitVideoSpanGesture(gesture) {
  if (!videoSpanGestureCurrent(gesture) || !gesture.released || gesture.approved !== gesture.change) {
    if (gesture === videoSpanGesture) endVideoSpanGesture('The timeline changed. Try the timing edit again.', true)
    return
  }
  const problem = videoSpanGestureProblem(gesture.item.id)
  if (problem) { endVideoSpanGesture(problem, true); return }
  const {change, revision, position} = gesture
  const changes = [change]
  if (doc.selection !== change.id) changes.push({op: 'select', id: change.id})
  endVideoSpanGesture('Saving timing…')
  let failure
  const saved = await apply(changes, revision, message => { failure = message })
  if (mode !== 'video') return
  if (saved) {
    if (focusedGroup && doc.selection === change.id) { focusedGroup = null; panels() }
    videoSpanGestureStatus(`${change.op === 'move_span' ? 'Moved to' : 'Trimmed to'} ${videoSpanLabel(position).toLowerCase()}.`)
  } else videoSpanGestureStatus(failure || 'Could not save the timing edit.', true)
}

function setupVideoSpanGestures(scroll) {
  scroll.addEventListener('pointerdown', startVideoSpanGesture)
  document.addEventListener('pointermove', updateVideoSpanGesture)
  document.addEventListener('pointerup', releaseVideoSpanGesture)
  document.addEventListener('pointercancel', event => {
    if (videoSpanGesture?.pointer === event.pointerId) {
      endVideoSpanGesture(videoSpanGesture.active ? 'Timing edit canceled.' : '')
    }
  })
  scroll.addEventListener('lostpointercapture', event => {
    if (videoSpanGesture?.pointer === event.pointerId && !videoSpanGesture.released) {
      endVideoSpanGesture('Timing edit canceled.')
    }
  })
  document.addEventListener('keydown', event => {
    if (event.key !== 'Escape' || !videoSpanGesture) return
    event.stopImmediatePropagation()
    event.preventDefault()
    endVideoSpanGesture('Timing edit canceled.')
  }, true)
}


function setupVideoLanes() {
  const panel = $('#video-lanes-view'), scroll = $('#video-lanes-scroll')
  setupVideoSpanGestures(scroll)
  panel.addEventListener('toggle', syncVideoLanes)
  new ResizeObserver(() => {
    if (!scroll.hidden && panel.open && !panel.hidden && videoLanes.projection) {
      renderVideoLaneTicks(videoLanes.projection.frames)
      syncVideoLanePlayhead(true)
    }
  }).observe(scroll)
  $('#video-lanes-retry').addEventListener('click', async () => {
    videoLanes.failed = null
    try {
      await reloadState()
    } catch (error) {
      videoLanes.failed = {revision: doc.revision, message: error.message || 'Could not read the saved timeline.'}
    }
    syncVideoLanes()
  })
  $('#video-lanes-zoom').addEventListener('change', () => {
    endVideoSpanGesture()
    if (!videoLanes.projection) return
    renderVideoLaneTicks(videoLanes.projection.frames)
    syncVideoLanePlayhead(true)
  })
  scroll.addEventListener('click', activateVideoLane)
  scroll.addEventListener('keydown', event => {
    const clip = event.target.closest('[data-video-lane-id]')
    if (!clip) return
    if (event.key === ' ' || event.key === 'Enter') { event.stopPropagation(); return }
    if (!['ArrowLeft','ArrowRight','Home','End'].includes(event.key)) return
    event.preventDefault()
    event.stopPropagation()
    const clips = [...clip.parentElement.querySelectorAll('[data-video-lane-id]')]
    const index = clips.indexOf(clip)
    const next = event.key === 'Home' ? 0 : event.key === 'End' ? clips.length - 1
      : Math.min(clips.length - 1, Math.max(0, index + (event.key === 'ArrowLeft' ? -1 : 1)))
    clips[next]?.focus()
  })
}

const movImportMedia = 'video/quicktime'
const movImportMaxBytes = 32 * 1024 * 1024
const movImportScope = 'Open a Motion JPEG MOV as a new project. Supports optional stereo PCM16, 1–128 frames, and files up to 32 MiB.'

function chooseMov() {
  if (busy || importing || drag) return
  const menu = $('#project-menu')
  if (menu.matches(':popover-open')) menu.hidePopover()
  $('#open-mov-file').click()
}

function movImportStatus(message, error = false) {
  const status = $('#video-import-status')
  status.hidden = !message
  status.textContent = message
  status.classList.toggle('error', error)
  if (message && mode !== 'video') say(message)
}

async function importMov(event) {
  const input = event.currentTarget, file = input.files[0]
  input.value = ''
  if (!file || importing || busy || drag) return
  if (!/\.mov$/i.test(file.name) && file.type !== movImportMedia) {
    movImportStatus('Choose a QuickTime MOV file.', true)
    return
  }
  if (!file.size || file.size > movImportMaxBytes) {
    movImportStatus('Choose a nonempty MOV file of at most 32 MiB.', true)
    return
  }
  importing = true
  const controls = document.querySelectorAll('[data-action="video-open-mov"]')
  for (const control of controls) control.disabled = true
  movImportStatus('Opening MOV…')
  try {
    const created = await request('/import-mov', {method: 'POST',
      headers: {'Content-Type': movImportMedia, 'X-Liris-Filename': encodeURIComponent(file.name)}, body: file})
    if (!/^\/projects\/[a-f0-9]{32}\/$/.test(created.url)) throw new Error('Studio did not return a valid project')
    movImportStatus('')
    location.assign(created.url + boardHash('video'))
  } catch (error) {
    movImportStatus(error.message || 'Could not open this MOV file.', true)
  } finally {
    importing = false
    for (const control of controls) control.disabled = false
  }
}

let timelineImportOpener, timelineImportUploading = false

function setupTimelineImport() {
  const dialog = $('#video-open-timeline-dialog')
  $('#open-timeline-file').addEventListener('change', importTimelineZip)
  $('#timeline-import-cancel').addEventListener('click', () => dialog.close())
  $('#timeline-import-choose').addEventListener('click', () => {
    if (busy || importing || drag || warnTimelineImportDrafts()) return
    timelineImportStatus('')
    $('#open-timeline-file').click()
  })
  dialog.addEventListener('cancel', event => {
    if (timelineImportUploading) event.preventDefault()
  })
  dialog.addEventListener('close', () => {
    const opener = timelineImportOpener
    timelineImportOpener = null
    if (!opener?.isConnected) return
    if (opener.id === 'project-open-timeline') {
      const menu = $('#project-menu')
      if (!menu.matches(':popover-open')) menu.showPopover()
    }
    opener.focus()
  })
}

function timelineImportStatus(message, error = false) {
  if (!$('#video-open-timeline-dialog').open) {
    movImportStatus(message, error)
    return
  }
  const status = $('#timeline-import-status')
  status.hidden = !message
  status.textContent = message
  status.classList.toggle('error', error)
  if (message) status.parentElement.scrollTop = 0
}

function chooseTimelineZip(opener) {
  if (busy || importing || drag || warnTimelineImportDrafts()) return
  const menu = $('#project-menu')
  if (menu.matches(':popover-open')) menu.hidePopover()
  timelineImportOpener = opener
  movImportStatus('')
  const dialog = $('#video-open-timeline-dialog')
  dialog.showModal()
  $('.timeline-import-body').scrollTop = 0
  timelineImportStatus('')
}

function hasMediaImportDrafts() {
  return [boardDrafts, projectColorDrafts, projectColorBindingDrafts, colorModeDrafts, prototypeDrafts, canvasFrameDrafts, canvasFrameItemDrafts, nodeAppearanceDrafts, gradientDrafts, strokeDrafts, videoSpanDrafts,
    videoKeyDrafts, videoShapeDrafts, videoHintDrafts, videoPathDrafts, videoEaseDrafts, audioDrafts, beatDrafts, docsDrafts, sheetDrafts, slideDrafts].some(drafts => drafts.size > 0)
    || Boolean(adjustmentDraft || videoSettingsDraft || typeDraft || sculptDraft || slideOutline?.text.trim())
}

function warnTimelineImportDrafts() {
  if (!hasMediaImportDrafts()) return false
  timelineImportStatus('Save or discard your active draft before opening a timeline ZIP.', true)
  return true
}

function timelineImportError(problem) {
  if (/^invalid (?:interchange|OTIO) ZIP package:/i.test(problem)) {
    return 'Could not read this ZIP. Choose a complete Final Cut Pro XML or OpenTimelineIO package.'
  }
  if (/no root timeline|exactly one root timeline/i.test(problem)) {
    return 'Put exactly one timeline.fcpxml or timeline.otio file at the ZIP root, then choose the ZIP again.'
  }
  if (/^invalid (?:OTIO JSON|FCPXML(?: XML)?):/i.test(problem)) {
    return `${problem} Export the timeline again, then choose the new ZIP.`
  }
  return problem || 'Could not open this timeline ZIP.'
}

async function importTimelineZip(event) {
  const input = event.currentTarget, file = input.files[0]
  input.value = ''
  if (!file || importing || busy || drag || warnTimelineImportDrafts()) return
  if (!/\.zip$/i.test(file.name)) {
    timelineImportStatus('Choose a Final Cut Pro XML or OpenTimelineIO ZIP.', true)
    return
  }
  if (!file.size || file.size > OTIO_MAX_BYTES) {
    timelineImportStatus('Choose a nonempty ZIP file of at most 64 MiB.', true)
    return
  }
  importing = timelineImportUploading = true
  const dialog = $('#video-open-timeline-dialog')
  const controls = document.querySelectorAll('[data-action="video-open-timeline"], #timeline-import-choose, #timeline-import-cancel')
  dialog.setAttribute('aria-busy', 'true')
  for (const control of controls) control.disabled = true
  timelineImportStatus('Opening timeline…')
  try {
    const created = await request('/import-timeline', {method: 'POST', headers: {
      'Content-Type': 'application/zip', 'X-Liris-Filename': encodeURIComponent(file.name),
    }, body: file})
    if (!/^\/projects\/[a-f0-9]{32}\/$/.test(created.url)) throw new Error('Studio did not return a valid project')
    timelineImportStatus('')
    if (hasMediaImportDrafts()) {
      window.addEventListener('beforeunload', event => {
        event.preventDefault()
        event.returnValue = ''
      }, {once: true})
    }
    location.assign(created.url + boardHash('video'))
  } catch (error) {
    timelineImportStatus(timelineImportError(error.message), true)
  } finally {
    importing = timelineImportUploading = false
    dialog.removeAttribute('aria-busy')
    for (const control of controls) control.disabled = false
    if (dialog.open) $('#timeline-import-choose').focus({preventScroll: true})
  }
}

let moviePlacement

function moviePlacementDialog() {
  return `<dialog id="video-place-mov-dialog" aria-labelledby="video-place-mov-heading">
    <form id="video-place-mov-form" novalidate>
      <h2 id="video-place-mov-heading">Place MOV</h2>
      <p id="video-place-mov-scope" class="muted"></p>
      <label for="video-place-mov-file">Movie file</label>
      <input id="video-place-mov-file" type="file" accept=".mov,video/quicktime" required>
      <div class="video-place-mov-fields">
        <label for="video-place-mov-id">Layer ID<input id="video-place-mov-id" type="text" spellcheck="false" required></label>
        <label for="video-place-mov-start">Timeline start<input id="video-place-mov-start" type="number" min="0" max="999999" step="1" required></label>
      </div>
      <div class="video-place-mov-presets" role="group" aria-label="Timeline placement">
        <button type="button" data-action="video-place-mov-current">Use playhead</button>
        <button type="button" data-action="video-place-mov-append">Append</button>
      </div>
      <div class="video-place-mov-range-row">
        <label for="video-place-mov-range">Source range</label>
        <select id="video-place-mov-range">
          <option value="full">Full movie</option><option value="excerpt">Excerpt</option>
        </select>
      </div>
      <div id="video-place-mov-excerpt" class="video-place-mov-fields" hidden>
        <label for="video-place-mov-from">First frame<input id="video-place-mov-from" type="number" min="0" max="127" step="1" value="0"></label>
        <label for="video-place-mov-to">Last frame (inclusive)<input id="video-place-mov-to" type="number" min="0" max="127" step="1" placeholder="End of source"></label>
      </div>
      <label class="video-place-mov-audio" for="video-place-mov-silent"><input id="video-place-mov-silent" type="checkbox" aria-describedby="video-place-mov-audio-hint">Place without audio</label>
      <p class="muted" id="video-place-mov-audio-hint">Compatible audio is linked to the picture. Select “Place without audio” to skip the soundtrack.</p>
      <p id="video-place-mov-status" role="status"></p>
      <p id="video-place-mov-error" role="alert" hidden></p>
      <div class="video-sequence-actions">
        <button type="button" data-action="video-place-mov-cancel">Cancel</button>
        <button type="button" data-action="video-place-mov-review" hidden>Review latest</button>
        <button class="cta" type="submit" id="video-place-mov-submit">Place MOV</button>
      </div>
    </form>
  </dialog>`
}

function nextMovieLayerId() {
  return uniqueLayerId('movie', new Set(audioClips().map(clip => clip.id)))
}

function moviePlacementInput() {
  const file = $('#video-place-mov-file').files[0]
  const id = $('#video-place-mov-id').value.trim()
  const start = $('#video-place-mov-start').valueAsNumber
  const excerpt = $('#video-place-mov-range').value === 'excerpt'
  const fromField = $('#video-place-mov-from'), toField = $('#video-place-mov-to')
  const from = excerpt && (fromField.value || fromField.validity.badInput) ? fromField.valueAsNumber : 0
  const to = excerpt && (toField.value || toField.validity.badInput) ? toField.valueAsNumber : null
  const count = to === null ? 0 : to - from + 1
  let problem = ''
  if (!doc.timeline) problem = 'Create a timeline before placing footage.'
  else if (!file) problem = 'Choose a Motion JPEG MOV, up to 32 MiB.'
  else if ((!/\.mov$/i.test(file.name) && file.type !== movImportMedia) || !file.size || file.size > movImportMaxBytes) {
    problem = 'Choose a nonempty MOV file of at most 32 MiB.'
  } else if (!/^[a-z_][a-z0-9_.-]*$/i.test(id)) problem = 'Use a layer ID starting with a letter or underscore, with letters, numbers, periods, hyphens, or underscores.'
  else if (layers.has(id) || groups.has(id)) problem = 'That layer ID is already in use.'
  else if (moviePlacement?.append && start >= 1_000_000) problem = 'The timeline is full. Choose an earlier start frame.'
  else if (!Number.isInteger(start) || start < 0 || start >= 1_000_000) problem = 'Enter a whole start frame from 0 to 999,999.'
  else if (!Number.isInteger(from) || from < 0 || from > 127
      || to !== null && (!Number.isInteger(to) || to < from || to > 127)) {
    problem = 'Enter an inclusive source range from 0 to 127.'
  } else if (count && start + count > 1_000_000) problem = 'The excerpt would extend beyond the maximum timeline length.'
  return {file, id, start, excerpt, from, to, count, problem, silent: $('#video-place-mov-silent').checked}
}

function syncMoviePlacement() {
  const opener = $('#video-place-mov')
  opener.disabled = !doc.timeline || busy || Boolean(moviePlacement?.placing)
  if (!moviePlacement) return
  const {placing, reviewing, revision, conflict, error, append, appendNotice} = moviePlacement
  const {start, excerpt, count, problem} = moviePlacementInput()
  const stale = conflict || revision !== doc.revision
  const form = $('#video-place-mov-form')
  const note = $('#video-place-mov-scope')
  const fps = doc.timeline?.fps
  note.textContent = fps
    ? `Timeline: ${doc.timeline.frames.toLocaleString()} frames at ${Number(fps.toFixed(8))} fps. Place a Motion JPEG MOV of 1–128 frames at the same rate.`
    : 'Create a video timeline to place a MOV.'
  note.title = fps ? `Exact timeline rate: ${fps} fps` : ''
  $('#video-place-mov-excerpt').hidden = !excerpt
  for (const input of form.querySelectorAll('input, select')) input.disabled = Boolean(placing || reviewing)
  for (const button of form.querySelectorAll('[data-action="video-place-mov-current"], [data-action="video-place-mov-append"]')) {
    button.disabled = Boolean(placing || reviewing || !doc.timeline
      || button.dataset.action.endsWith('append') && doc.timeline.frames >= 1_000_000)
  }
  $('[data-action="video-place-mov-cancel"]').disabled = Boolean(placing)
  const review = $('[data-action="video-place-mov-review"]')
  review.hidden = !stale
  review.disabled = Boolean(placing || reviewing)
  const submit = $('#video-place-mov-submit')
  submit.disabled = Boolean(stale || problem || placing || reviewing || busy)
  submit.textContent = placing ? 'Placing…' : 'Place MOV'
  const status = $('#video-place-mov-status')
  const placement = count ? `${count} ${count === 1 ? 'frame' : 'frames'} at ${start}–${start + count - 1} on the timeline.`
    : `Starts at frame ${start}. The timeline extends if needed.`
  const appendStatus = appendNotice || (append ? `Append at frame ${start}.` : '')
  status.textContent = placing ? 'Reading and placing movie…' : reviewing ? 'Reading latest timeline…'
    : stale ? 'The project changed. Review the latest timeline to keep your selected file and settings.'
      : [appendStatus, problem || placement].filter(Boolean).join(' ')
  const failure = $('#video-place-mov-error')
  failure.textContent = error || ''
  failure.hidden = !error || stale
}

function openMoviePlacement() {
  if (mode !== 'video' || !doc.timeline || busy || importing || drag || moviePlacement) return
  stopVideo()
  $('#video-place-mov-form').reset()
  $('#video-place-mov-start').value = videoFrame
  $('#video-place-mov-id').value = nextMovieLayerId()
  moviePlacement = {revision: doc.revision}
  syncMoviePlacement()
  $('#video-place-mov-dialog').showModal()
  $('#video-place-mov-file').focus()
}

async function placeMovie(event) {
  event.preventDefault()
  const target = moviePlacement
  if (mode !== 'video' || !target || target.conflict || target.revision !== doc.revision || target.placing
    || target.reviewing || busy || importing || drag) return
  const {file, id, start, from, to, excerpt, problem, silent} = moviePlacementInput()
  if (problem) { syncMoviePlacement(); return }
  const query = new URLSearchParams({revision: target.revision, id, start})
  if (excerpt && from) query.set('from', from)
  if (excerpt && to !== null) query.set('to', to)
  if (silent) query.set('silent', 'true')
  target.placing = true
  target.error = ''
  syncMoviePlacement()
  let placed = false
  try {
    const response = await fetch(projectPrefix + '/place-mov?' + query, {method: 'POST',
      headers: {'Content-Type': movImportMedia}, body: file})
    if (response.status === 409) target.conflict = true
    await jsonReply(response)
    placed = true
    await reloadState()
    $('#video-place-mov-dialog').close()
    if (mode === 'video') seekVideo(start)
    say(`Placed MOV at frame ${start}.`)
  } catch (error) {
    if (placed) {
      $('#video-place-mov-dialog').close()
      say('The movie was placed. Refresh Studio to see the saved layer.')
    } else target.error = error.message || 'Could not place the movie.'
  } finally {
    target.placing = false
    syncMoviePlacement()
  }
}

async function moviePlacementAction(action) {
  if (action === 'video-place-mov-open') { openMoviePlacement(); return }
  const target = moviePlacement
  if (!target || target.placing) return
  if (action === 'video-place-mov-cancel') $('#video-place-mov-dialog').close()
  else if (action === 'video-place-mov-current' || action === 'video-place-mov-append') {
    if (!doc.timeline) return
    target.append = action.endsWith('append')
    target.appendNotice = ''
    $('#video-place-mov-start').value = target.append ? doc.timeline.frames : videoFrame
    target.error = ''
    syncMoviePlacement()
  } else if (action === 'video-place-mov-review' && !target.reviewing) {
    target.reviewing = true
    syncMoviePlacement()
    try {
      await reloadState()
      if (target !== moviePlacement) return
      if (target.append && doc.timeline) {
        const input = $('#video-place-mov-start'), previous = input.valueAsNumber
        input.value = doc.timeline.frames
        if (previous !== doc.timeline.frames) {
          target.appendNotice = `The timeline end moved. Append now starts at frame ${doc.timeline.frames}.`
        }
      }
      target.revision = doc.revision
      target.conflict = false
      target.error = ''
    } catch (error) {
      if (target === moviePlacement) say(error.message)
    } finally {
      target.reviewing = false
      syncMoviePlacement()
      if (target === moviePlacement) $('#video-place-mov-submit').focus()
    }
  }
}

function setupMoviePlacement() {
  const dialog = $('#video-place-mov-dialog'), form = $('#video-place-mov-form')
  dialog.addEventListener('cancel', event => { if (moviePlacement?.placing) event.preventDefault() })
  dialog.addEventListener('close', () => { moviePlacement = null })
  form.addEventListener('input', event => {
    if (!moviePlacement) return
    if (event.target.id === 'video-place-mov-start') {
      moviePlacement.append = false
      moviePlacement.appendNotice = ''
    }
    moviePlacement.error = ''
    syncMoviePlacement()
  })
  form.addEventListener('submit', placeMovie)
}

const sequenceMaxFiles = 128, sequenceMaxBytes = 16 * 1024 * 1024
let sequencePlacement, sequencePlacing = false

function videoSequenceDialog() {
  return `<dialog id="video-sequence-dialog" aria-labelledby="video-sequence-heading">
    <form id="video-sequence-form">
      <h2 id="video-sequence-heading">Place PNG sequence</h2>
      <p class="muted">Select consecutive numbered PNGs with matching dimensions. Studio places one image per frame.</p>
      <label for="video-sequence-files">PNG frames</label>
      <input type="file" id="video-sequence-files" accept=".png,image/png" multiple required>
      <div class="video-sequence-position">
        <label for="video-sequence-start">Start frame<input id="video-sequence-start" type="number" min="0" step="1" required></label>
        <label for="video-sequence-x">X position<input id="video-sequence-x" type="number" step="any" required value="0"></label>
        <label for="video-sequence-y">Y position<input id="video-sequence-y" type="number" step="any" required value="0"></label>
      </div>
      <output id="video-sequence-summary"></output>
      <p id="video-sequence-error" role="alert" hidden></p>
      <div class="video-sequence-actions">
        <button type="button" data-action="video-sequence-cancel">Cancel</button>
        <button type="button" data-action="video-sequence-review" hidden>Use current revision</button>
        <button class="cta" type="submit" id="video-sequence-submit">Place sequence</button>
      </div>
    </form>
  </dialog>`
}

function sequencePlacementInput() {
  const files = [...$('#video-sequence-files').files]
  const bytes = files.reduce((total, file) => total + file.size, 0)
  const start = $('#video-sequence-start').valueAsNumber
  const x = $('#video-sequence-x').valueAsNumber, y = $('#video-sequence-y').valueAsNumber
  let problem = ''
  if (!doc.timeline) problem = 'Create a timeline before placing a sequence.'
  else if (files.length < 2 || files.length > sequenceMaxFiles) problem = 'Choose 2–128 numbered PNG frames.'
  else if (files.some(file => !/\.png$/i.test(file.name) || !file.size)) problem = 'Each frame must be a nonempty PNG file.'
  else if (bytes > sequenceMaxBytes) problem = 'Choose frames totaling at most 16 MiB.'
  else if (!Number.isInteger(start) || start < 0 || start + files.length > doc.timeline.frames) {
    problem = `Choose a start that fits all ${files.length} frames in the timeline.`
  } else if (!Number.isFinite(x) || !Number.isFinite(y)) problem = 'Enter finite X and Y positions.'
  return {files, bytes, start, x, y, problem}
}

function sequencePlacementError(message) {
  const error = $('#video-sequence-error')
  error.textContent = message
  error.hidden = !message
}

function syncSequencePlacement() {
  const open = $('[data-action="video-sequence-open"]')
  open.disabled = !doc.timeline || doc.timeline.frames < 2 || busy || sequencePlacing
  open.title = open.disabled && !sequencePlacing && !busy ? 'Create a timeline with at least two frames' : 'Place PNG sequence'
  if (!sequencePlacement) return
  const {files, bytes, start, problem} = sequencePlacementInput()
  const stale = sequencePlacement.conflict || sequencePlacement.revision !== doc.revision
  const summary = $('#video-sequence-summary')
  const size = bytes < 1024 * 1024 ? `${Math.ceil(bytes / 1024)} KiB` : `${(bytes / (1024 * 1024)).toFixed(2)} MiB`
  summary.textContent = sequencePlacing ? 'Preparing and placing frames…' : !files.length
    ? '2–128 frames, up to 16 MiB total.' : problem ||
      `${files.length} frames · ${size} · Frames ${start}–${start + files.length - 1}`
  $('#video-sequence-start').max = Math.max(0, (doc.timeline?.frames ?? 0) - Math.max(2, files.length))
  $('#video-sequence-submit').disabled = Boolean(stale || problem || sequencePlacing || busy)
  $('[data-action="video-sequence-cancel"]').disabled = sequencePlacing
  $('[data-action="video-sequence-review"]').hidden = !stale || sequencePlacing
  for (const input of $('#video-sequence-form').querySelectorAll('input')) input.disabled = sequencePlacing
  if (stale && !sequencePlacing) sequencePlacementError('The project changed. Review the current revision to keep your selected frames and placement.')
}

function openVideoSequence() {
  if (mode !== 'video' || !doc.timeline || doc.timeline.frames < 2 || busy || drag || sequencePlacing) return
  stopVideo()
  $('#video-sequence-form').reset()
  $('#video-sequence-start').value = videoFrame
  sequencePlacement = {revision: doc.revision}
  sequencePlacementError('')
  syncSequencePlacement()
  $('#video-sequence-dialog').showModal()
  $('#video-sequence-files').focus()
}

function sequenceFileBase64(file) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onerror = () => reject(new Error(`Could not read ${file.name}.`))
    reader.onload = () => resolve(reader.result.slice(reader.result.indexOf(',') + 1))
    reader.readAsDataURL(file)
  })
}

async function placeVideoSequence(event) {
  event.preventDefault()
  const target = sequencePlacement
  if (mode !== 'video' || !target || sequencePlacing || busy || target.conflict || target.revision !== doc.revision) return
  const {files, start, x, y, problem} = sequencePlacementInput()
  if (problem) { sequencePlacementError(problem); return }
  const id = uniqueLayerId('sequence')
  sequencePlacing = true
  sequencePlacementError('')
  syncSequencePlacement()
  let placed = false
  try {
    const frames = []
    for (const file of files) frames.push({name: file.name, png: await sequenceFileBase64(file)})
    if (doc.revision !== target.revision) return
    const response = await fetch(projectPrefix + '/place-sequence', {method: 'POST',
      headers: {'Content-Type': 'application/json'},
      body: JSON.stringify({revision: target.revision, id, start, x, y, frames})})
    if (response.status === 409) target.conflict = true
    await jsonReply(response)
    placed = true
    await reloadState()
    $('#video-sequence-dialog').close()
    if (mode === 'video') seekVideo(start)
    say(`Placed ${frames.length} PNG frames.`)
  } catch (error) {
    if (placed) {
      $('#video-sequence-dialog').close()
      say('The sequence was placed. Refresh Studio to see the saved layer.')
    } else sequencePlacementError(error.message || 'Could not place this sequence.')
  } finally {
    sequencePlacing = false
    syncSequencePlacement()
  }
}

async function reviewVideoSequence() {
  const target = sequencePlacement
  if (!target || sequencePlacing) return
  try {
    await reloadState()
    if (target !== sequencePlacement) return
    target.revision = doc.revision
    target.conflict = false
    sequencePlacementError('')
    syncSequencePlacement()
    $('#video-sequence-submit').focus()
  } catch (error) {
    sequencePlacementError(error.message)
  }
}

function setupVideoSequence() {
  const dialog = $('#video-sequence-dialog')
  const form = $('#video-sequence-form')
  dialog.addEventListener('cancel', event => { if (sequencePlacing) event.preventDefault() })
  dialog.addEventListener('close', () => { sequencePlacement = null })
  form.addEventListener('input', () => {
    if (!sequencePlacement?.conflict && sequencePlacement?.revision === doc.revision) sequencePlacementError('')
    syncSequencePlacement()
  })
  form.addEventListener('submit', placeVideoSequence)
}

// Preload nearby frames and hold the last displayed image only while a requested frame is loading.
const sequenceCache = new Map(), sequencePending = new Set(), sequenceAttempts = new Map()
const sequenceWanted = new Set(), sequenceAwaiting = new Set()
const sequenceCacheMaxBytes = 24 * 1024 * 1024
let sequenceCacheBytes = 0, sequenceDrawRequest = 0

function makeRoomForSequenceFrame(size) {
  const fits = () => sequenceCache.size < 24 && sequenceCacheBytes + size <= sequenceCacheMaxBytes
  if (fits()) return true
  const visible = new Set([...rasterNodes.values()].filter(item => item.node.isConnected).map(item => item.href))
  for (const [asset, frame] of sequenceCache) {
    if (visible.has(frame.url) || sequenceWanted.has(asset)) continue
    URL.revokeObjectURL(frame.url)
    sequenceCache.delete(asset)
    sequenceCacheBytes -= frame.size
    if (fits()) return true
  }
  return false
}

function prefetchSequenceAsset(asset) {
  const path = pngAssetPath(asset)
  if (!path || sequencePending.size >= 4 || sequenceCache.has(asset) || sequencePending.has(asset)
    || sequenceAttempts.get(asset) === videoFrame) return
  if (sequenceAttempts.size >= 256) sequenceAttempts.delete(sequenceAttempts.keys().next().value)
  sequenceAttempts.set(asset, videoFrame)
  sequencePending.add(asset)
  void (async () => {
    let url, retained = false
    try {
      const response = await fetch(path)
      if (!response.ok) return
      const blob = await response.blob()
      if (blob.type !== 'image/png' || blob.size > sequenceMaxBytes || !makeRoomForSequenceFrame(blob.size)) return
      url = URL.createObjectURL(blob)
      const image = new Image()
      image.src = url
      await image.decode()
      if (!makeRoomForSequenceFrame(blob.size)) return
      sequenceCache.set(asset, {url, size: blob.size})
      sequenceCacheBytes += blob.size
      retained = true
    } catch {
      // A native asset URL remains available if preloading fails or memory is full.
    } finally {
      if (url && !retained) URL.revokeObjectURL(url)
      sequencePending.delete(asset)
      if (mode === 'video' && playback && !drag && sequenceAwaiting.has(asset) && !sequenceDrawRequest) {
        sequenceDrawRequest = requestAnimationFrame(() => {
          sequenceDrawRequest = 0
          if (mode === 'video' && playback && !drag) draw()
        })
      }
    }
  })()
}

function sequenceRasterFrame(layer) {
  const sequence = layer.raster?.sequence
  if (!sequence || !layer.visible) return layer
  const index = videoFrame - sequence.start
  const asset = sequence.frames[index]
  if (!asset) return {...layer, visible: false}
  sequenceWanted.add(asset)
  prefetchSequenceAsset(asset)
  prefetchSequenceAsset(sequence.frames[index + 1])
  prefetchSequenceAsset(sequence.frames[index + 2])
  return {...layer, sequenceAsset: asset}
}

function sequencePlacementRange(layer) {
  const source = layer.raster?.sequence
  return source ? {start: Math.max(0, source.start), end: Math.min(doc.timeline.frames, source.start + source.frames.length)}
    : {start: 0, end: doc.timeline.frames}
}

const videoCutModes = {
  slip: 'Choose a different part of the source. The clip stays in place.',
  roll: 'Move one cut between the selected clip and its neighbor. The outer edges stay fixed.',
  slide: 'Move the selected clip and its keys. Both neighboring clips adjust to meet it.',
  ripple: 'Change the clip’s duration. Media starting at or after the original edge shifts with it.',
}
let videoCut

function videoCutDialog() {
  return `<dialog id="video-cut-dialog" aria-labelledby="video-cut-heading">
    <form id="video-cut-form" novalidate>
      <header class="video-cut-header"><div>
        <h2 id="video-cut-heading">Footage edit</h2><p id="video-cut-layer" class="muted"></p>
      </div><button type="button" data-action="video-cut-close" aria-label="Close footage edit">${icon('x')}</button></header>
      <div class="video-cut-modes" role="group" aria-label="Footage edit">
        ${Object.keys(videoCutModes).map(mode => `<button type="button" data-action="video-cut-mode:${mode}" aria-pressed="false">${mode[0].toUpperCase() + mode.slice(1)}</button>`).join('')}
      </div>
      <p class="muted" id="video-cut-description"></p>
      <label id="video-cut-roll-field" for="video-cut-roll-neighbor" hidden>Adjacent clip
        <select id="video-cut-roll-neighbor"></select>
      </label>
      <div id="video-cut-slide-fields" hidden>
        <label for="video-cut-left">Earlier clip<select id="video-cut-left"></select></label>
        <label for="video-cut-right">Later clip<select id="video-cut-right"></select></label>
      </div>
      <div id="video-cut-ripple-fields" hidden>
        <label for="video-cut-edge">Ripple edge<select id="video-cut-edge" aria-describedby="video-cut-edge-hint">
          <option value="out">Out · source tail</option><option value="in">In · source head</option>
        </select></label>
        <p id="video-cut-edge-hint" class="muted"></p>
      </div>
      <div class="video-cut-delta">
        <label for="video-cut-frames">Shift in frames</label>
        <div class="video-cut-stepper">
          <button type="button" data-action="video-cut-step:-1" aria-label="Decrease shift by one frame">−</button>
          <input id="video-cut-frames" type="number" min="-2147483648" max="2147483647" step="1" value="0">
          <button type="button" data-action="video-cut-step:1" aria-label="Increase shift by one frame">+</button>
        </div>
      </div>
      <p id="video-cut-status" role="status"></p>
      <p id="video-cut-error" role="alert" hidden></p>
      <div id="video-cut-preview" hidden></div>
      <footer class="video-cut-actions">
        <button type="button" data-action="video-cut-close">Cancel</button>
        <button type="button" data-action="video-cut-review" hidden>Review latest</button>
        <button type="submit" id="video-cut-apply" class="cta" disabled>Apply shift</button>
      </footer>
    </form>
  </dialog>`
}

function videoCutNeighbors(layer) {
  const earlier = [], later = []
  if (layer?.span) {
    const parent = parents.get(layer.id)
    for (const item of doc.layers) {
      if (item.id === layer.id || !item.raster?.sequence || !item.span
          || lockedNodes.has(item.id) || parents.get(item.id) !== parent) continue
      if (item.span.end === layer.span.start) earlier.push(item)
      if (item.span.start === layer.span.end) later.push(item)
    }
  }
  return {earlier, later}
}

function updateVideoCutOptions() {
  const layer = layers.get(videoCut.id)
  const {earlier, later} = videoCutNeighbors(layer)
  videoCut.neighbors = {earlier, later}
  for (const [selector, items] of [['#video-cut-left', earlier], ['#video-cut-right', later],
    ['#video-cut-roll-neighbor', [...earlier, ...later]]]) {
    const select = $(selector), previous = select.value
    const roll = selector === '#video-cut-roll-neighbor'
    const options = items.map(item => {
      const side = item.span.end === layer.span.start ? 'Earlier' : 'Later'
      const name = title(item)
      const ambiguous = items.some(other => other.id !== item.id && title(other) === name
        && other.span.start === item.span.start && other.span.end === item.span.end)
      const label = `${roll ? side + ' · ' : ''}${name}${ambiguous ? ' (' + item.id + ')' : ''} · ${videoSpanLabel(item.span)}`
      return new Option(label, item.id)
    })
    const replaced = previous && !items.some(item => item.id === previous)
    if (replaced) videoCut.replacements.add(selector)
    else if (previous) videoCut.replacements.delete(selector)
    if (!options.length) select.replaceChildren(new Option('None available', ''))
    else if (videoCut.replacements.has(selector)) select.replaceChildren(new Option('Choose a replacement…', ''), ...options)
    else select.replaceChildren(...options)
    if (previous && !replaced) select.value = previous
    select.disabled = !options.length
  }
  $('#video-cut-layer').textContent = layer ? title(layer) : 'Selected clip removed'
}

function videoCutRequest() {
  const {earlier, later} = videoCut.neighbors
  const {id, mode} = videoCut, layer = layers.get(id)
  if (!layer?.raster?.sequence || !doc.timeline) return {problem: 'This PNG sequence is no longer available.'}
  if (lockedNodes.has(id)) return {problem: 'Unlock the selected clip before editing its footage.'}
  const frames = $('#video-cut-frames').valueAsNumber
  if (!Number.isInteger(frames) || frames < -2147483648 || frames > 2147483647) return {problem: 'Enter a whole signed frame shift.'}
  let change = {op: 'slip', id, frames}, ids = [id]
  if (mode === 'roll') {
    const neighbor = $('#video-cut-roll-neighbor').value
    if (!neighbor) return {problem: earlier.length || later.length
      ? 'The previous neighbor is unavailable. Choose a replacement for this cut.'
      : 'Roll needs an unlocked sequence clip that touches either end.'}
    const fromEarlier = earlier.some(item => item.id === neighbor)
    const left = fromEarlier ? neighbor : id
    const right = fromEarlier ? id : neighbor
    change = {op: 'roll', left, right, frames}
    ids = [left, right]
  }
  if (mode === 'slide') {
    const left = $('#video-cut-left').value, right = $('#video-cut-right').value
    if (!left || !right) return {problem: earlier.length && later.length
      ? 'A previous neighbor is unavailable. Choose a replacement before sliding.'
      : 'Slide needs unlocked sequence clips touching both ends.'}
    change = {op: 'slide', left, id, right, frames}
    ids = [left, id, right]
  }
  if (mode === 'ripple') {
    const edge = $('#video-cut-edge').value
    if (edge !== 'in' && edge !== 'out') return {problem: 'Choose the source head or tail.'}
    change = {op: 'ripple', id, edge, frames}
  }
  const pending = ids.map(id => layers.get(id)).find(item =>
    item && (videoSpanDrafts.has(item.id) || videoSpanHasKeyDraft(item)))
  if (pending) return {problem: `Save or discard the timing or keyframe draft for ${title(pending)} before editing its footage.`}
  return {change}
}

function videoCutAffectedDraft(result) {
  if (!result?.applied_frames) return ''
  for (const {id} of result.layers) {
    const layer = layers.get(id)
    if (layer && (videoSpanDrafts.has(id) || videoSpanHasKeyDraft(layer))) {
      return `Save or discard the timing or keyframe draft for ${title(layer)} before applying.`
    }
  }
  for (const {id} of result.audio ?? []) {
    const clip = audioClips().find(item => item.id === id)
    if (clip && clipHasDraft(clip)) return `Save or discard the Audio draft for ${audioName(clip)} before applying.`
  }
  const timeline = result.timeline
  if (timeline && timeline.before !== timeline.after && videoSettingsDraft) {
    return 'Save or discard the timeline settings draft before applying Ripple.'
  }
  if (timeline && timeline.after < timeline.before) {
    for (const draft of [...videoKeyDrafts.values(), ...videoShapeDrafts.values()]) {
      if (draft.frame >= timeline.after) {
        const layer = layers.get(draft.id)
        return `Save or discard the keyframe draft on ${layer ? title(layer) : draft.id} at frame ${draft.frame} before shortening the timeline.`
      }
    }
  }
  return ''
}

const signedVideoCut = value => value < 0 ? `−${-value}` : value > 0 ? `+${value}` : '0'
const videoCutShift = value => `${signedVideoCut(value)} ${Math.abs(value) === 1 ? 'frame' : 'frames'}`
const videoCutRange = (start, end) => end === start + 1 ? String(start) : `${start}–${end - 1}`

function renderVideoCutPreview(result) {
  const output = $('#video-cut-preview')
  output.hidden = !result
  if (!result) {
    output.replaceChildren()
    return
  }
  const source = videoCut.mode === 'slip'
  const ripple = videoCut.mode === 'ripple'
  const {layers: affected, timeline, audio = []} = result
  let first = 0, last = 1
  if (source) last = layers.get(videoCut.id).raster.sequence.frames.length
  else if (ripple && timeline) last = Math.max(timeline.before, timeline.after)
  else {
    first = Math.min(...affected.map(item => Math.min(item.before.start, item.after.start)))
    last = Math.max(...affected.map(item => Math.max(item.before.end, item.after.end)))
  }
  const band = (timing, color) => {
    const start = source ? timing.source_in : timing.start
    const end = source ? timing.source_out : timing.end
    return `<span class="video-cut-band band-${color}" style="left:${100 * (start - first) / (last - first)}%;width:${100 * (end - start) / (last - first)}%"></span>`
  }
  const colorIndex = i => i % 3
  const stripLabel = source ? 'Source' : 'Timeline'
  const strips = ripple ? '' : `<div class="video-cut-strips" aria-hidden="true">
    <span>${stripLabel} before</span><div>${affected.map((item, i) => band(item.before, colorIndex(i))).join('')}</div>
    <span>${stripLabel} after</span><div>${affected.map((item, i) => band(item.after, colorIndex(i))).join('')}</div>
    </div>`
  const pair = (before, after) => before === after ? escape(before)
    : `<span class="muted">${escape(before)}</span><span aria-hidden="true"> → </span><span class="sheet-sr"> to </span><strong>${escape(after)}</strong>`
  const audioPreview = audio.length ? `<details class="video-cut-audio" ${videoCut.audioOpen ? 'open' : ''}>
    <summary>${audio.length} ${ripple ? 'affected audio' : 'paired audio'} ${audio.length === 1 ? 'clip' : 'clips'}</summary>
    <div class="video-cut-ranges">${audio.map(({id, linked_layer, before, after}) => {
      const clip = audioClips().find(clip => clip.id === id)
      const label = ripple ? linked_layer ? 'Paired · samples' : 'Independent · samples' : 'Samples'
      return `<section data-audio-id="${escape(id)}">
        <h3>${escape(clip ? audioName(clip) : id)}<small>${label}</small></h3>
        <dl><dt>Timeline</dt><dd>${pair(videoCutRange(before.start, before.start + before.length), videoCutRange(after.start, after.start + after.length))}</dd>
        <dt>Source</dt><dd>${pair(videoCutRange(before.offset, before.offset + before.length), videoCutRange(after.offset, after.offset + after.length))}</dd></dl>
      </section>`
    }).join('')}</div>
  </details>` : ''
  const layerCard = (item, i) => {
    const layer = layers.get(item.id), color = colorIndex(i)
    const role = item.id === videoCut.id ? 'Selected' : ripple ? 'Shifted' : i === 0 ? 'Earlier' : 'Later'
    const {before, after} = item
    const hasSource = [before.source_in, before.source_out, after.source_in, after.source_out].every(Number.isInteger)
    return `<section data-layer-id="${escape(item.id)}">
      <h3><i class="video-cut-band band-${color}" aria-hidden="true"></i>${escape(layer ? title(layer) : item.id)}<small>${role}</small></h3>
      ${ripple ? `<div class="video-ripple-strip" title="Before above, after below" aria-hidden="true"><div>${band(before, color)}</div><div>${band(after, color)}</div></div>` : ''}
      <dl><dt>Timeline</dt><dd>${pair(videoCutRange(before.start, before.end), videoCutRange(after.start, after.end))}</dd>
      ${hasSource ? `<dt>Source</dt><dd>${pair(videoCutRange(before.source_in, before.source_out), videoCutRange(after.source_in, after.source_out))}</dd>` : ''}</dl>
    </section>`
  }
  const downstream = affected.length - 1
  const layersPreview = ripple ? `<div class="video-cut-ranges">${layerCard(affected[0], 0)}</div>
    ${downstream ? `<details id="video-ripple-layers" ${videoCut.rippleLayersOpen ? 'open' : ''}>
      <summary>${downstream} shifted ${downstream === 1 ? 'layer' : 'layers'}</summary>
      <div class="video-cut-ranges">${affected.slice(1).map((item, i) => layerCard(item, i + 1)).join('')}</div>
    </details>` : ''}` : `<div class="video-cut-ranges">${affected.map(layerCard).join('')}</div>`
  const duration = ripple && timeline ? `<div id="video-ripple-duration">
    <span>Timeline length</span><span>${pair(String(timeline.before), String(timeline.after))} frames
    ${timeline.after !== timeline.before ? `<small>(${signedVideoCut(timeline.after - timeline.before)})</small>` : ''}</span>
  </div>` : ''
  output.innerHTML = duration + strips + layersPreview + audioPreview +
    `<p class="muted">Ranges show the first and last included ${audio.length ? 'frames or samples' : 'frames'}.</p>`
}

function syncVideoCut() {
  if (!videoCut) return
  const target = videoCut, stale = target.conflict || target.revision !== doc.revision
  const {change, problem} = videoCutRequest()
  const approved = target.result && target.signature === JSON.stringify(change) && !stale
  const result = approved ? target.result : null
  const draftProblem = videoCutAffectedDraft(result)
  const status = $('#video-cut-status')
  const limits = result ? `Allowed range ${signedVideoCut(result.min_frames)} to ${signedVideoCut(result.max_frames)}.` : ''
  status.textContent = stale ? 'Project changed. Review the latest cut before applying.'
    : target.applying ? 'Applying footage edit…' : problem || draftProblem || (target.controller || target.timer ? 'Checking cut…'
      : result ? (result.applied_frames !== result.requested_frames
        ? `Limited to ${videoCutShift(result.applied_frames)}. ${limits}`
        : result.applied_frames ? `Shift ${videoCutShift(result.applied_frames)}. ${limits}` : `No change. ${limits}`) : '')
  status.hidden = !status.textContent
  const error = $('#video-cut-error')
  error.hidden = !target.error || stale
  error.textContent = target.error || ''
  $('#video-cut-description').textContent = videoCutModes[target.mode]
  $('#video-cut-roll-field').hidden = target.mode !== 'roll'
  $('#video-cut-slide-fields').hidden = target.mode !== 'slide'
  $('#video-cut-ripple-fields').hidden = target.mode !== 'ripple'
  $('#video-cut-edge-hint').textContent = $('#video-cut-edge').value === 'in'
    ? 'Positive trims the head. Negative restores earlier frames. The timeline start stays fixed.'
    : 'Positive extends the tail. Negative trims it.'
  $('[data-action="video-cut-review"]').hidden = !stale
  $('[data-action="video-cut-review"]').disabled = target.applying || target.reviewing
  const form = $('#video-cut-form')
  form.querySelectorAll('[data-action^="video-cut-mode:"]').forEach(button => {
    button.disabled = target.applying
    button.setAttribute('aria-pressed', String(button.dataset.action === 'video-cut-mode:' + target.mode))
  })
  for (const input of form.querySelectorAll('input, select, [data-action="video-cut-close"], [data-action^="video-cut-step:"]')) {
    input.disabled = target.applying || (input.tagName === 'SELECT' && ![...input.options].some(option => option.value))
  }
  const applyButton = $('#video-cut-apply')
  applyButton.textContent = target.mode === 'ripple' ? 'Apply ripple' : 'Apply shift'
  applyButton.disabled = Boolean(!result?.applied_frames || draftProblem || target.applying || busy || drag)
  if (target.displayed !== result) {
    renderVideoCutPreview(result)
    target.displayed = result
  }
}

function stopVideoCutPreview(target) {
  clearTimeout(target.timer)
  target.timer = null
  target.controller?.abort()
  target.controller = null
}

function scheduleVideoCutPreview(delay = 160) {
  const target = videoCut
  if (!target || target.applying) return
  stopVideoCutPreview(target)
  target.result = null
  target.error = ''
  const {change} = videoCutRequest()
  if (change && !target.conflict && target.revision === doc.revision) {
    target.timer = setTimeout(() => previewVideoCut(target, change), delay)
  }
  syncVideoCut()
}

async function previewVideoCut(target, change) {
  target.timer = null
  if (target !== videoCut || target.revision !== doc.revision) { syncVideoCut(); return }
  const controller = new AbortController()
  target.controller = controller
  syncVideoCut()
  try {
    const response = await fetch(projectPrefix + '/preview-edit', {
      method: 'POST', headers: {'Content-Type': 'application/json'}, signal: controller.signal,
      body: JSON.stringify({revision: target.revision, change}),
    })
    if (target !== videoCut || controller.signal.aborted) return
    if (response.status === 409) target.conflict = true
    const result = await jsonReply(response)
    if (target !== videoCut || controller.signal.aborted || result.revision !== doc.revision) return
    target.signature = JSON.stringify(change)
    target.result = result
  } catch (error) {
    if (!controller.signal.aborted && target === videoCut) target.error = error.message
  } finally {
    if (target === videoCut && target.controller === controller) {
      target.controller = null
      syncVideoCut()
    }
  }
}

function openVideoCut() {
  const layer = videoLayer()
  if (!layer?.raster?.sequence || busy || drag || lockedNodes.has(layer.id)) return
  stopVideo()
  videoCut = {id: layer.id, mode: 'slip', revision: doc.revision, replacements: new Set()}
  $('#video-cut-frames').value = 0
  $('#video-cut-edge').value = 'out'
  for (const selector of ['#video-cut-left', '#video-cut-right', '#video-cut-roll-neighbor']) $(selector).replaceChildren()
  updateVideoCutOptions()
  scheduleVideoCutPreview(0)
  $('#video-cut-dialog').showModal()
  $('#video-cut-frames').focus()
  $('#video-cut-frames').select()
}

async function applyVideoCut(event) {
  event.preventDefault()
  const target = videoCut
  if (mode !== 'video' || !target || target.applying || busy || drag || target.conflict || target.revision !== doc.revision) return
  const {change} = videoCutRequest()
  if (!target.result?.applied_frames || target.signature !== JSON.stringify(change) || videoCutAffectedDraft(target.result)) return
  target.applying = true
  syncVideoCut()
  let error
  const accepted = await apply([change], target.revision, message => { error = message })
  target.applying = false
  if (accepted && target === videoCut) {
    $('#video-cut-dialog').close()
    say(`${target.mode[0].toUpperCase() + target.mode.slice(1)} applied.`)
  } else if (target === videoCut) {
    target.error = error || 'The footage edit could not be applied.'
    if (/revision conflict/i.test(target.error)) target.conflict = true
    syncVideoCut()
  }
}

async function videoCutAction(action, value) {
  const target = videoCut
  if (action === 'video-cut-open') { openVideoCut(); return }
  if (!target || target.applying) return
  if (action === 'video-cut-close') $('#video-cut-dialog').close()
  else if (action === 'video-cut-mode' && Object.hasOwn(videoCutModes, value)) {
    target.mode = value
    scheduleVideoCutPreview(0)
  } else if (action === 'video-cut-step') {
    const input = $('#video-cut-frames'), delta = Number(value)
    if (delta !== 1 && delta !== -1) return
    const current = Number.isInteger(input.valueAsNumber) ? input.valueAsNumber : 0
    input.value = Math.max(-2147483648, Math.min(2147483647, current + delta))
    scheduleVideoCutPreview()
  } else if (action === 'video-cut-review' && !target.reviewing) {
    target.reviewing = true
    syncVideoCut()
    try {
      await reloadState()
      if (target !== videoCut) return
      target.revision = doc.revision
      target.conflict = false
      updateVideoCutOptions()
      scheduleVideoCutPreview(0)
      $('#video-cut-frames').focus()
    } catch (error) {
      if (target === videoCut) {
        target.error = error.message
        say(error.message)
      }
    } finally {
      target.reviewing = false
      syncVideoCut()
    }
  }
}

function setupVideoCut() {
  const dialog = $('#video-cut-dialog'), form = $('#video-cut-form')
  dialog.addEventListener('toggle', event => {
    if (!videoCut || !event.target.isConnected) return
    if (event.target.id === 'video-ripple-layers') videoCut.rippleLayersOpen = event.target.open
    if (event.target.matches('.video-cut-audio')) videoCut.audioOpen = event.target.open
  }, true)
  dialog.addEventListener('cancel', event => { if (videoCut?.applying) event.preventDefault() })
  dialog.addEventListener('close', () => {
    if (videoCut) stopVideoCutPreview(videoCut)
    videoCut = null
  })
  form.addEventListener('input', () => scheduleVideoCutPreview())
  form.addEventListener('submit', applyVideoCut)
}

const videoScaleAxes = ['scale_x', 'scale_y']
const videoScalePoints = (channels, axis) => channels?.[videoProperties.indexOf(axis)] ?? []

function videoAreaAxisKeys(channels, axis, draft) {
  const keys = videoScalePoints(channels, axis)
  const pending = draft?.revision === doc.revision && draft.fields[axis]
  if (!pending?.checked) return {count: keys.length, first: keys[0]?.[1]}
  const value = pending.value === undefined ? undefined : videoValueFromField(pending.value, axis)
  if (value === null) return {count: keys.length, first: keys[0]?.[1]}
  const count = keys.length + Number(!keys.some(([frame]) => frame === videoFrame))
  const first = !keys.length || videoFrame <= keys[0][0] ? value ?? keys[0]?.[1] ?? 1 : keys[0][1]
  return {count, first}
}

function videoAreaDriver(layer, channels, draft) {
  if (!layer.keep_area) return null
  const [x, y] = videoScaleAxes.map(axis => videoAreaAxisKeys(channels, axis, draft))
  if ((x.count >= 2) === (y.count >= 2)) return null
  return x.count >= 2 ? {axis: 'scale_x', other: 'scale_y', first: x.first}
    : {axis: 'scale_y', other: 'scale_x', first: y.first}
}

const negativeVideoNumber = value => value < 0 || Object.is(value, -0)

function videoAreaDerivedScale(baseline, initial, driver) {
  if (driver === 0 || baseline === 0) return baseline
  const value = baseline * (initial / driver)
  if (initial === 0 || Number.isFinite(value) && value !== 0) return value
  const negative = (negativeVideoNumber(baseline) !== negativeVideoNumber(initial)) !== negativeVideoNumber(driver)
  const magnitude = Math.exp(Math.log(Math.abs(baseline)) + Math.log(Math.abs(initial)) - Math.log(Math.abs(driver)))
  return (negative ? -1 : 1) * Math.min(magnitude, Number.MAX_VALUE)
}

function videoGeometricScale(a, b, mix) {
  if (mix === 0) return a
  if (mix === 1) return b
  const start = Math.abs(a), end = Math.abs(b), ratio = end / start
  const magnitude = ratio > 0 && Number.isFinite(ratio) ? start * ratio ** mix
    : Math.exp(Math.log(start) * (1 - mix) + Math.log(end) * mix)
  return Math.sign(a) * Math.max(Math.min(start, end), Math.min(Math.max(start, end), magnitude))
}

function videoAreaPreviewText(layer) {
  const draft = currentVideoKeyDraft()
  const driver = videoAreaDriver(layer, videoChannels.get(layer.id), draft)
  if (!driver) return layer.keep_area
    ? 'Scale keys ease by ratio. Key both axes to control them independently.' : ''
  const source = driver.axis === 'scale_x' ? 'X' : 'Y', target = source === 'X' ? 'Y' : 'X'
  const sample = sampleVideoLayer(layer, draft, !playback, false)
  const value = videoChannelValue(sample, driver.other)
  const percent = value * 100
  if (playback) return `Scale ${target} follows ${source} during playback.`
  const rendered = Number.isFinite(percent) ? `${Number(percent.toPrecision(5))}%` : `${value.toExponential(4)}×`
  return `Scale ${target} follows ${source} at ${rendered}. Fields show editable values.`
}

async function toggleVideoKeepArea(control) {
  const layer = mode === 'video' && doc.timeline && videoLayer()
  if (!layer || busy || drag || videoPathDrag || playback || layer.locked ||
    control.dataset.layerId !== layer.id || Number(control.dataset.revision) !== doc.revision) return
  await apply([{op: 'set_keep_area', id: layer.id, enabled: !layer.keep_area}], Number(control.dataset.revision))
  if (mode === 'video' && videoLayer()?.id === layer.id) $('#video-keep-area')?.focus({preventScroll: true})
}

function sampleVideoLayer(layer, draft, previewEasing = false, motionPath = true, deriveArea = true) {
  const channels = videoChannels.get(layer.id)
  if (!doc.timeline) return layer
  const track = motionPath && layer.motion_paths?.find(path => path.from <= videoFrame && videoFrame <= path.to)
  const point = track?.samples?.[videoFrame - track.from]
  if (!channels && !draft && !point && !(previewEasing && currentVideoShapeDraft(layer))) return layer
  const result = {...layer}
  for (const [index, points] of (channels || []).entries()) {
    if (!points.length) continue
    let first = 0, last = points.length - 1
    const key = videoProperties[index]
    if (key === 'shape') continue
    if (videoFrame <= points[first][0]) { result[key] = points[first][1]; continue }
    if (videoFrame >= points[last][0]) { result[key] = points[last][1]; continue }
    while (last - first > 1) {
      const mid = (first + last) >> 1
      if (points[mid][0] <= videoFrame) first = mid
      else last = mid
    }
    const [before, a, saved] = points[first], [after, b] = points[last]
    const curve = previewEasing ? videoEasePreview(layer, key, before, after, saved) : saved
    if (curve === 'hold') { result[key] = a; continue }
    const time = (videoFrame - before) / (after - before)
    const eased = videoEasedTime(curve, time)
    const mix = eased ?? time
    let value
    const geometric = layer.keep_area && videoScaleAxes.includes(key) && a !== 0 && b !== 0 && Math.sign(a) === Math.sign(b)
    if (geometric) {
      value = a === b ? a : videoGeometricScale(a, b, mix)
    } else if (negativeVideoNumber(a) !== negativeVideoNumber(b)) {
      const left = a * (after - videoFrame), right = b * (videoFrame - before)
      value = eased == null && Number.isFinite(left) && Number.isFinite(right)
        ? (left + right) / (after - before) : a * (1 - mix) + b * mix
    } else value = a + (b - a) * mix
    result[key] = Math.max(Math.min(a, b), Math.min(Math.max(a, b), value))
  }
  if (draft?.revision === doc.revision) {
    for (const [key, {checked, value}] of Object.entries(draft.fields)) {
      if (!checked || value === undefined) continue
      const number = videoValueFromField(value, key)
      if (number != null) result[key] = number
    }
  }
  const areaDriver = deriveArea && videoAreaDriver(layer, channels, draft)
  if (areaDriver) {
    const {axis, other, first} = areaDriver
    result[other] = videoAreaDerivedScale(videoChannelValue(result, other), first, videoChannelValue(result, axis))
  }
  const shapeDraft = previewEasing && currentVideoShapeDraft(layer)
  const candidate = shapeDraft?.revision === doc.revision ? videoShapePayload(videoShapeDraftValues(layer, shapeDraft)) : null
  const shape = candidate || sampleVideoShape(layer, previewEasing)
  if (shape) {
    result.kind = shape.kind
    result.width = shape.width
    result.height = shape.height
    result.fill = isUnpaintedVideoClip(layer) ? 'none' : shape.fill
    result.d = shape.d
    result.view_width = shape.kind === 'path' ? shape.width : undefined
    result.view_height = shape.kind === 'path' ? shape.height : undefined
  }
  if (point) {
    result.x = point[0] - videoChannelValue(result, 'anchor_x')
    result.y = point[1] - videoChannelValue(result, 'anchor_y')
    result.rotation = videoChannelValue(result, 'rotation') + point[2]
  }
  return result
}

function videoLayerPose(layer) {
  if (!videoMotionProperties.some(key => layer[key] !== undefined)) return layer
  const sx = videoChannelValue(layer, 'scale_x'), sy = videoChannelValue(layer, 'scale_y')
  if (sx === 0 || sy === 0) return {...layer, visible: false, videoCollapsed: true}
  const angle = videoChannelValue(layer, 'rotation') % 360
  if (sx === 1 && sy === 1 && angle === 0) return layer
  const x = layer.x + videoChannelValue(layer, 'anchor_x')
  const y = layer.y + videoChannelValue(layer, 'anchor_y')
  const quarter = angle / 90
  const index = (quarter + 4) % 4
  const radians = angle * Math.PI / 180
  const sin = Number.isInteger(quarter) ? [0, 1, 0, -1][index] : Math.sin(radians)
  const cos = Number.isInteger(quarter) ? [1, 0, -1, 0][index] : Math.cos(radians)
  const a = sx * cos, b = sx * sin, c = -sy * sin, d = sy * cos
  const local = [a, b, c, d, (1 - a) * x - c * y, (1 - d) * y - b * x]
  if (!local.every(Number.isFinite)) return {...layer, visible: false, videoCollapsed: true}
  const transform = matrixValues(new DOMMatrix(layer.transform || undefined).multiply(new DOMMatrix(local)))
  if (!transform.every(Number.isFinite)) return {...layer, visible: false, videoCollapsed: true}
  return {...layer, transform}
}

function selectedVideoKeys() {
  return videoLayer()?.keyframes || []
}

function adjacentVideoKeys(keys = selectedVideoKeys()) {
  let low = 0, high = keys.length
  while (low < high) {
    const middle = (low + high) >> 1
    if (keys[middle].frame < videoFrame) low = middle + 1
    else high = middle
  }
  return [keys[low - 1]?.frame, keys[keys[low]?.frame === videoFrame ? low + 1 : low]?.frame]
}

function updateVideoTransport() {
  const timeline = doc.timeline
  const end = (timeline?.frames || 1) - 1
  for (const id of ['video-frame', 'video-scrub']) {
    const input = $('#' + id)
    input.max = end
    input.value = videoFrame
    input.disabled = !timeline
  }
  const keys = selectedVideoKeys()
  const transport = $('#video-transport')
  transport.toggleAttribute('data-empty-timeline', !timeline)
  $('#video-empty-timeline').hidden = Boolean(timeline)
  const [previous, next] = adjacentVideoKeys(keys)
  const controls = {
    start: videoFrame === 0, previous: previous === undefined,
    next: next === undefined, end: videoFrame === end,
  }
  for (const [name, disabled] of Object.entries(controls)) {
    transport.querySelector(`[data-action="video-${name}"]`).disabled = !timeline || disabled
  }
  const play = transport.querySelector('[data-action="video-play"]')
  play.disabled = !timeline
  const label = playback ? playback.controller ? 'Cancel playback' : 'Pause' : 'Play'
  play.setAttribute('aria-label', label)
  play.title = label
  if (play.dataset.playing !== label) {
    play.dataset.playing = label
    play.innerHTML = label === 'Pause' ? '<span class="pause-bars" aria-hidden="true"></span>'
      : icon(label === 'Cancel playback' ? 'x' : 'play')
  }
  const mute = transport.querySelector('[data-action="video-mute"]')
  mute.disabled = !audioLength()
  mute.setAttribute('aria-pressed', String(videoMuted))
  if (mute.dataset.muted !== String(videoMuted)) {
    mute.dataset.muted = videoMuted
    mute.innerHTML = icon(videoMuted ? 'slash' : 'waves') + (videoMuted ? 'Muted' : 'Sound')
  }
  const sound = playback?.controller ? 'Loading saved mix…' : videoSoundStatus || (audioLength() ? '' : 'No audio in this project')
  const soundStatus = $('#video-sound-status')
  if (soundStatus.textContent !== sound) soundStatus.textContent = sound
  $('#video-time').textContent = timeline ? `${(videoFrame / timeline.fps).toFixed(3)} s` : 'Set a timeline to start'
  $('#video-key-count').textContent = keys.length ? `${keys.length} ${keys.length === 1 ? 'keyframe' : 'keyframes'}` : ''
  const markers = $('#video-markers')
  markers.querySelector('[aria-current]')?.removeAttribute('aria-current')
  markers.querySelector(`[data-action="video-marker:${videoFrame}"]`)?.setAttribute('aria-current', 'true')
  markers.style.setProperty('--playhead', `${end ? 100 * videoFrame / end : 0}%`)
  const layer = videoLayer()
  syncVideoSpan(layer, timeline && layer ? videoLayerSpan(layer) : null)
  syncSequencePlacement()
  syncMoviePlacement()
  syncVideoCut()
  syncVideoLanes()
}

const hasVideoAudio = () => Boolean(doc.timeline && doc.audio)

function videoSampleBoundary(frame, rate, fps) {
  const value = frame * rate / fps
  const nearest = Math.round(value)
  return Math.floor(Math.abs(value - nearest) <= 2 * Number.EPSILON * Math.abs(value) ? nearest : value)
}

function videoWavRange() {
  const timeline = doc?.timeline
  const rate = doc?.audio?.sample_rate
  if (!timeline || !rate) return null
  const from = $('#video-wav-from').valueAsNumber, to = $('#video-wav-to').valueAsNumber
  if (!Number.isInteger(from) || !Number.isInteger(to) || from < 0 || to < from || to >= timeline.frames) return null
  const first = videoSampleBoundary(from, rate, timeline.fps)
  const stop = videoSampleBoundary(to + 1, rate, timeline.fps)
  return {from, to, first, stop}
}

function updateVideoWav() {
  const hasAudio = hasVideoAudio(), end = (doc.timeline?.frames || 1) - 1
  const open = $('#video-wav-export').matches(':popover-open')
  $('#video-wav-settings').disabled = !hasAudio
  for (const key of ['from', 'to']) {
    const input = $('#video-wav-' + key)
    input.max = end
    input.disabled = !hasAudio || Boolean(videoWavDownload)
    if (!videoWavTouched[key] && open) input.value = key === 'from' ? 0 : end
  }
  const range = videoWavRange()
  const depth = $('#video-wav-depth')
  depth.disabled = !hasAudio || Boolean(videoWavDownload)
  const length = range && range.stop - range.first
  const exceeds = range && range.stop > AUDIO_MAX_FRAME
  const notice = $('#video-wav-limit')
  const text = !hasAudio ? 'Create a timeline and add audio to export a mix.'
    : !range ? `Enter an inclusive range from 0 to ${end}.`
      : exceeds ? `The range ends past sample ${AUDIO_MAX_FRAME.toLocaleString()}. Choose an earlier last frame.`
        : length > wavMaxFrames(depth.value) ? 'This mix exceeds 32 MiB. Shorten the range or choose a lower depth.' : ''
  notice.hidden = !text
  if (notice.textContent !== text) notice.textContent = text
  $('#video-wav-info').textContent = range && !exceeds
    ? `${(range.stop - range.first).toLocaleString()} sample frames · ${doc.audio.sample_rate.toLocaleString()} Hz stereo` : ''
  $('#video-wav-download').disabled = Boolean(text || videoWavDownload)
}

function setupVideoWav() {
  const popover = $('#video-wav-export')
  popover.addEventListener('beforetoggle', event => {
    if (event.newState === 'open' && mode === 'video' && doc) {
      stopVideo()
      for (const key of ['from', 'to']) {
        if (!videoWavTouched[key]) $('#video-wav-' + key).value = key === 'from' ? 0 : (doc.timeline?.frames || 1) - 1
      }
      updateVideoWav()
    } else if (event.newState === 'closed') videoWavDownload?.abort()
  })
  for (const key of ['from', 'to']) $('#video-wav-' + key).addEventListener('input', () => {
    videoWavTouched[key] = true
    $('#video-wav-error').hidden = true
    $('#video-wav-status').hidden = true
    updateVideoWav()
  })
  $('#video-wav-depth').addEventListener('change', () => {
    $('#video-wav-error').hidden = true
    $('#video-wav-status').hidden = true
    updateVideoWav()
  })
  $('#video-wav-form').addEventListener('submit', downloadVideoWav)
  $('#video-wav-cancel').addEventListener('click', () => videoWavDownload?.abort())
}

async function downloadVideoWav(event) {
  event.preventDefault()
  const range = videoWavRange()
  const depth = $('#video-wav-depth').value
  if (mode !== 'video' || videoWavDownload || !range || range.stop > AUDIO_MAX_FRAME ||
      range.stop - range.first > wavMaxFrames(depth)) return
  const controller = new AbortController()
  videoWavDownload = controller
  const query = new URLSearchParams({revision: doc.revision, from: range.from, to: range.to, bit_depth: depth})
  const filename = project.filename.replace(/\.(svg|wav)$/i, '') + '-video.wav'
  const popover = $('#video-wav-export')
  const form = event.currentTarget
  const status = $('#video-wav-status'), error = $('#video-wav-error')
  const cancel = $('#video-wav-cancel'), control = $('#video-wav-download')
  status.hidden = error.hidden = true
  form.setAttribute('aria-busy', 'true')
  control.textContent = `Rendering ${label}…`
  cancel.hidden = false
  updateVideoWav()
  cancel.focus()
  try {
    const blob = await readWav('/video.wav?' + query, controller.signal)
    controller.signal.throwIfAborted()
    saveDownload(blob, filename)
    videoWavDownload = null
    if (popover.matches(':popover-open')) {
      popover.hidePopover()
      $('#video-wav-settings').focus()
    }
  } catch (failure) {
    if (controller.signal.aborted) {
      if (popover.matches(':popover-open')) {
        status.textContent = 'WAV export canceled.'
        status.hidden = false
      }
    } else {
      error.textContent = failure.message || 'WAV export failed'
      error.hidden = false
    }
  } finally {
    if (videoWavDownload === controller) videoWavDownload = null
    form.removeAttribute('aria-busy')
    cancel.hidden = true
    control.innerHTML = icon('download') + 'Download WAV'
    updateVideoWav()
    if (popover.matches(':popover-open') && !control.disabled) control.focus()
  }
}

function renderVideoMarkers() {
  const end = (doc.timeline?.frames || 1) - 1
  const markers = $('#video-markers'), positions = new Set()
  markers.replaceChildren()
  for (const {frame} of selectedVideoKeys()) {
    const percent = end ? 100 * frame / end : 0
    // Coalesce crowded marks. Previous/next still visits every key.
    const position = Math.round(percent * 4)
    if (positions.has(position)) continue
    positions.add(position)
    const marker = document.createElement('button')
    marker.type = 'button'
    marker.className = 'video-marker'
    marker.dataset.action = 'video-marker:' + frame
    marker.style.left = percent + '%'
    marker.setAttribute('aria-label', 'Go to keyframe ' + frame)
    marker.title = 'Frame ' + frame
    markers.append(marker)
  }
}

function rememberVideoDetails() {
  const motion = $('.video-motion'), easing = $('.video-easing'), shape = $('.video-shape'), hints = $('.video-shape-hints')
  if (motion) videoMotionOpen = motion.open
  if (easing) videoEaseOpen = easing.open
  if (shape) videoShapeOpen = shape.open
  if (hints) videoHintsOpen = hints.open
  const pathPanel = $('.video-path-panel')
  if (pathPanel) videoPathOpen = pathPanel.open
  const advanced = $('.video-path-advanced')
  if (advanced) videoPathAdvancedOpen = advanced.open
}

function renderVideoKeys() {
  rememberVideoDetails()
  const panel = $('#video-key-panel')
  if (!panel) return
  const focused = document.activeElement
  const hintFocus = focused?.id === 'video-keep-area' ? focused.id : focused?.closest('[data-video-hints], [data-video-path]') && focused.id
  const previous = focused?.closest('[data-video-key], [data-video-shape]')
  const field = previous && (focused.name || (focused.type === 'submit' ? 'submit' : ''))
  panel.innerHTML = videoKeyInspector()
  if (hintFocus) $('#' + hintFocus)?.focus({preventScroll: true})
  const next = panel.querySelector(previous?.hasAttribute('data-video-shape') ? '[data-video-shape]' : '[data-video-key]')
  if (field && next?.dataset.videoKey === previous.dataset.videoKey && next?.dataset.videoShape === previous.dataset.videoShape
    && next.dataset.frame === previous.dataset.frame) {
    next.querySelector(field === 'submit' ? '[type=submit]:enabled'
      : `[name="${CSS.escape(field)}"]:enabled`)?.focus({preventScroll: true})
  }
}

function seekVideo(frame) {
  if (mode !== 'video' || !doc.timeline || !Number.isFinite(frame)) return
  stopVideo(false)
  videoFrame = Math.min(doc.timeline.frames - 1, Math.max(0, Math.trunc(frame)))
  updateVideoTransport()
  renderVideoKeys()
  draw()
}

function stopVideo(updateControls = true) {
  if (!playback) return
  const session = playback
  playback = null
  videoSoundStatus = ''
  session.controller?.abort()
  cancelAnimationFrame(session.request)
  if (session.source) {
    session.source.stop()
    session.source.disconnect()
    session.gain.disconnect()
  }
  $('#editor')?.removeAttribute('data-playing')
  if (updateControls && mode === 'video') {
    updateVideoTransport()
    renderVideoKeys()
    draw()
  }
}

async function toggleVideo() {
  if (mode !== 'video' || !doc.timeline || busy || drag) return
  if (playback) { stopVideo(); return }
  const {fps, frames} = doc.timeline, revision = doc.revision, end = frames - 1
  if (videoFrame === end) videoFrame = 0
  const startFrame = videoFrame, duration = (frames - startFrame) / fps
  const sample = videoSampleBoundary(startFrame, audioRate(), fps)
  const withMix = sample < audioLength()
  const controller = withMix ? new AbortController() : null
  const session = {request: 0, controller, source: null, gain: null}
  const current = () => playback === session && mode === 'video' && doc.revision === revision
  playback = session
  videoSoundStatus = ''
  $('#editor').setAttribute('data-playing', '')
  updateVideoTransport()
  renderVideoKeys()
  draw()

  let clock = () => performance.now() / 1000, origin
  if (withMix) {
    try {
      audioContext ||= new AudioContext()
      await audioContext.resume()
      if (!current()) return
      if (!audioMix || audioMix.revision !== revision) {
        const wave = await readBounce(revision, controller.signal)
        const buffer = await decodeMix(wave)
        if (!current()) return
        audioMix = {revision, buffer}
      }
      const offset = sample / audioRate()
      if (offset < audioMix.buffer.duration) {
        const source = audioContext.createBufferSource()
        source.buffer = audioMix.buffer
        const gain = audioContext.createGain()
        gain.gain.value = videoMuted ? 0 : 1
        source.connect(gain).connect(audioContext.destination)
        origin = audioContext.currentTime
        source.start(origin, offset, duration)
        session.source = source
        session.gain = gain
        clock = () => audioContext.currentTime
      }
    } catch (error) {
      if (!current()) return
      if (error.status === 409) {
        stopVideo()
        say(error.message)
        return
      }
      videoSoundStatus = 'Audio unavailable. Playing silently.'
      say(videoSoundStatus)
    }
  }
  if (!current()) return
  session.controller = null
  origin ??= clock()
  updateVideoTransport()
  const tick = () => {
    if (!current()) return
    const elapsed = Math.max(0, clock() - origin)
    const frame = Math.min(end, startFrame + Math.floor(elapsed * fps))
    if (frame !== videoFrame) {
      videoFrame = frame
      updateVideoTransport()
      draw()
    }
    if (elapsed >= duration) stopVideo()
    else session.request = requestAnimationFrame(tick)
  }
  session.request = requestAnimationFrame(tick)
}

document.addEventListener('visibilitychange', () => {
  if (document.hidden) {
    if (drag?.brush) endPhotoStroke(false)
    stopVideo(); stopAudio()
  }
})

function videoAction(action, value, control, event) {
  if (mode !== 'video') return
  if (action.startsWith('video-place-mov-')) moviePlacementAction(action)
  else if (action.startsWith('video-cut-')) videoCutAction(action, value)
  else if (action === 'video-sequence-open') openVideoSequence()
  else if (action === 'video-sequence-cancel' && !sequencePlacing) $('#video-sequence-dialog').close()
  else if (action === 'video-sequence-review') reviewVideoSequence()
  else if (action === 'video-span-controls') {
    stopVideo()
    tab = 'design'
    $('#inspector').classList.add('show')
    panels()
    $('#video-span-panel')?.scrollIntoView({block: 'nearest'})
    $('#video-span-start')?.focus({preventScroll: true})
  } else if (action.startsWith('video-span-')) editVideoSpan(action.slice('video-span-'.length))
  else if (action.startsWith('video-ease-')) {
    videoEaseAction(action, control)
    updateVideoTransport()
  }
  else if (action.startsWith('video-link-')) videoLinkAction(action)
  else if (action.startsWith('video-shape-')) videoShapeAction(action, control)
  else if (action === 'video-keep-area') toggleVideoKeepArea(control)
  else if (action.startsWith('video-path-')) videoPathAction(action, control)
  else if (action.startsWith('video-hint-')) videoHintAction(action, control, event)
  else if (action === 'video-settings') {
    stopVideo()
    tab = 'design'
    $('#inspector').classList.add('show')
    panels()
    const field = $('[data-video-settings] input[name="fps"]:enabled') || $('[data-video-settings] input[name="frames"]')
    field?.focus()
  } else if (action === 'video-play') toggleVideo()
  else if (action === 'video-mute') {
    videoMuted = !videoMuted
    if (playback?.gain) playback.gain.gain.value = videoMuted ? 0 : 1
    updateVideoTransport()
  } else if (action === 'video-start') seekVideo(0)
  else if (action === 'video-end') seekVideo((doc.timeline?.frames || 1) - 1)
  else if (action === 'video-marker') seekVideo(Number(value))
  else if (action === 'video-next') seekVideo(adjacentVideoKeys()[1])
  else if (action === 'video-previous') seekVideo(adjacentVideoKeys()[0])
  else if (action === 'video-remove') removeVideoKey()
  else if (action === 'video-discard-settings' && videoSettingsDraft && !busy) {
    videoSettingsDraft = null
    panels()
    $('[data-video-settings] input[name="frames"]')?.focus({preventScroll: true})
  } else if (action === 'video-review-settings' && videoSettingsDraft) {
    videoSettingsDraft.revision = doc.revision
    panels()
  } else if (action === 'video-review-key' || action === 'video-discard-key') {
    const draft = currentVideoKeyDraft()
    if (!draft || busy || playback) return
    if (action === 'video-review-key') draft.revision = doc.revision
    else videoKeyDrafts.delete(videoKeyId(draft.id, draft.frame))
    updateVideoTransport()
    renderVideoKeys()
    draw()
    $('[data-video-key] [type=submit]:enabled')?.focus({preventScroll: true})
  }
}

document.addEventListener('toggle', event => {
  if (event.target.matches('.video-easing') && event.target.isConnected) videoEaseOpen = event.target.open
  if (event.target.matches('.video-motion') && event.target.isConnected) videoMotionOpen = event.target.open
  if (event.target.matches('.video-shape') && event.target.isConnected) videoShapeOpen = event.target.open
  if (event.target.matches('.video-shape-hints') && event.target.isConnected) videoHintsOpen = event.target.open
}, true)

const videoSpanDrafts = new Map()

function videoLayerSpan(layer) {
  return layer.span || {start: 0, end: doc.timeline.frames}
}

function videoSpanContains(layer, frame) {
  return !layer.span || (frame >= layer.span.start && frame < layer.span.end)
}

function videoSpanLabel(span) {
  return span.start === span.end - 1 ? `Frame ${span.start}` : `Frames ${span.start}–${span.end - 1}`
}

const videoLinkChoices = new Map()
const videoLinkErrors = new Map()

function linkedAudioForLayer(id) {
  return id ? audioClips().find(clip => clip.linked_layer === id) : null
}

function videoLinkInspector(layer) {
  const linked = linkedAudioForLayer(layer.id)
  const clips = audioClips().filter(clip => !clip.linked_layer)
  const choice = videoLinkChoices.get(layer.id)
  const available = clips.some(clip => clip.id === choice?.clip && !clip.locked)
  const stale = choice && choice.revision !== doc.revision
  const locked = lockedNodes.has(layer.id) || linked?.locked
  const error = videoLinkErrors.get(layer.id)
  const select = !linked && clips.length ? `<select id="video-link-clip"
      aria-label="Audio clip to link" aria-describedby="video-link-status video-link-hint">
      <option value="" ${choice ? '' : 'selected'}>Choose an audio clip…</option>
      ${choice && !clips.some(clip => clip.id === choice.clip)
        ? `<option value="${escape(choice.clip)}" selected disabled>Unavailable · ${escape(choice.clip)}</option>` : ''}
      ${clips.map(clip => `<option value="${escape(clip.id)}" ${choice?.clip === clip.id ? 'selected' : ''}
        ${clip.locked ? 'disabled' : ''}>${escape(audioName(clip))} · ${audioTime(clip.start)}${clip.locked ? ' (locked)' : ''}</option>`).join('')}
    </select>` : ''
  return `<section id="video-link" class="video-link-panel" aria-label="Linked audio"
    data-layer-id="${escape(layer.id)}" data-linked-clip="${escape(linked?.id || '')}" data-revision="${doc.revision}">
    <div class="video-link-heading"><strong>Linked audio</strong>${linked
      ? '<button type="button" data-action="video-link-remove">Unlink</button>' : ''}</div>
    <p id="video-link-status" class="muted">${linked ? escape(audioName(linked)) : 'No clip linked'}</p>
    ${select ? `<div class="video-link-row">${select}
      <button type="button" data-action="video-link-apply" ${available && !stale && !locked ? '' : 'disabled'}>Link</button></div>` : ''}
    <p id="video-link-hint" class="muted">${locked
      ? (lockedNodes.has(layer.id) ? 'Unlock the picture layer to change its link.' : 'Unlock the paired clip in Audio to change timing or unlink.')
      : linked ? 'Timing edits carry the paired sound. Unlink to change either clip’s timing independently.'
        : clips.length ? 'Link a clip with matching source and timeline timing.' : 'Place an unlinked audio clip in Audio to pair it.'}</p>
    ${!linked && stale ? `<p class="muted" role="status">${available
      ? 'Project changed. Review this clip before linking.' : 'The previous choice is unavailable. Choose another clip.'}</p>
      ${available ? '<button type="button" data-action="video-link-review">Review latest</button>' : ''}` : ''}
    ${error ? `<p id="video-link-error" role="alert">${escape(error)}</p>` : ''}
  </section>`
}

function syncVideoLink(layer) {
  const panel = $('#video-link')
  if (!panel || panel.dataset.layerId !== layer.id) return
  const linked = linkedAudioForLayer(layer.id)
  const locked = Boolean(lockedNodes.has(layer.id) || linked?.locked)
  const inactive = Boolean(busy || playback || drag)
  const selected = videoLinkChoices.get(layer.id)
  const available = audioClips().some(clip => clip.id === selected?.clip && !clip.linked_layer && !clip.locked)
  const select = $('#video-link-clip')
  if (select) select.disabled = locked || inactive
  const link = panel.querySelector('[data-action="video-link-apply"]')
  if (link) link.disabled = locked || inactive || !available || selected.revision !== doc.revision
  const unlink = panel.querySelector('[data-action="video-link-remove"]')
  if (unlink) unlink.disabled = locked || inactive
  const review = panel.querySelector('[data-action="video-link-review"]')
  if (review) review.disabled = locked || inactive || !available
}

function rememberVideoLink(input) {
  if (input.id !== 'video-link-clip') return false
  const panel = input.closest('#video-link'), layer = videoLayer()
  if (!layer || !panel || panel.dataset.layerId !== layer.id || input.disabled) return true
  videoLinkErrors.delete(layer.id)
  if (input.value) videoLinkChoices.set(layer.id, {clip: input.value, revision: Number(panel.dataset.revision)})
  else videoLinkChoices.delete(layer.id)
  panels()
  return true
}

async function videoLinkAction(action) {
  const layer = videoLayer(), panel = $('#video-link')
  if (!layer?.raster?.sequence || !panel || panel.dataset.layerId !== layer.id
      || busy || playback || drag || lockedNodes.has(layer.id)) return
  const id = layer.id, linked = linkedAudioForLayer(id), choice = videoLinkChoices.get(id)
  const available = audioClips().some(clip => clip.id === choice?.clip && !clip.linked_layer && !clip.locked)
  if (action === 'video-link-review') {
    if (!linked && available && choice.revision !== doc.revision) {
      choice.revision = doc.revision
      videoLinkErrors.delete(id)
      panels()
      $('[data-action="video-link-apply"]:enabled')?.focus({preventScroll: true})
    }
    return
  }
  const unlink = action === 'video-link-remove'
  if (unlink ? !linked || linked.locked || linked.id !== panel.dataset.linkedClip
    : Boolean(linked) || !available) return
  const revision = unlink ? Number(panel.dataset.revision) : choice.revision
  if (revision !== doc.revision) return
  const change = unlink ? {op: 'unlink', id} : {op: 'link', id, clip: choice.clip}
  videoLinkErrors.delete(id)
  const saved = await apply([change], revision, message => videoLinkErrors.set(id, message))
  if (saved) videoLinkChoices.delete(id)
  if (mode === 'video') {
    panels()
    if (videoLayer()?.id === id) {
      const next = saved && !unlink ? $('[data-action="video-link-remove"]') : $('#video-link-clip')
      next?.focus({preventScroll: true})
    }
  }
}


function videoSpanInspector() {
  const layer = videoLayer()
  if (!layer || !doc.timeline) return ''
  const span = videoLayerSpan(layer), draft = videoSpanDrafts.get(layer.id)
  const source = layer.raster?.sequence, limit = sequencePlacementRange(layer)
  return `<section class="block video-span-panel" id="video-span-panel" aria-label="Layer timing">
    <div class="video-span-heading"><h3>Layer timing</h3>
      ${source ? '<button type="button" data-action="video-cut-open" title="Slip, roll, slide, or ripple">Footage edits…</button>' : ''}
    </div>
    ${source ? `<p id="video-sequence-info" class="muted">Image sequence · ${source.frames.length} source frames · ${layer.raster.width} × ${layer.raster.height} px</p>` : ''}
    <p id="video-span-summary" class="muted"></p>
    ${source ? videoLinkInspector(layer) : ''}
    <form data-video-span="${escape(layer.id)}" data-revision="${draft?.revision ?? doc.revision}" novalidate>
      <fieldset>
        <div class="pair">
          <label class="field">Start frame<input id="video-span-start" name="start" type="number" min="${limit.start}" max="${limit.end - 1}" step="1" required value="${escape(draft?.fields.start ?? span.start)}"></label>
          <label class="field">End frame<input id="video-span-end" aria-label="End frame (exclusive)" name="end" type="number" min="${limit.start + 1}" max="${limit.end}" step="1" required value="${escape(draft?.fields.end ?? span.end)}"></label>
        </div>
        <p class="muted">The end frame is exclusive.</p>
        <button type="submit" class="cta" id="video-span-apply">Apply range</button>
        <div class="video-span-quick">
          <button type="button" data-action="video-span-trim-start" title="Make the playhead the first visible frame">Start here</button>
          <button type="button" data-action="video-span-trim-end" title="Make the playhead the last visible frame">End here</button>
          <button type="button" data-action="video-span-split">Split here</button>
        </div>
        <div class="video-span-move">
          <label class="field">Move start to<input id="video-span-move" name="move" type="number" min="0" max="${doc.timeline.frames - (span.end - span.start)}" step="1" value="${escape(draft?.fields.move ?? span.start)}"></label>
          <button type="button" data-action="video-span-move" title="Move the range and all its keys">Move</button>
        </div>
          <p class="muted">Move shifts the range and its keyframes together.</p>
        <button type="button" data-action="video-span-clear">${source ? 'Restore source range' : 'Reset to full timeline'}</button>
      </fieldset>
      <p id="video-span-review" role="status" hidden></p>
      <div class="video-span-draft">
        <button type="button" data-action="video-span-review" hidden>Use current revision</button>
        <button type="button" data-action="video-span-discard" hidden>Discard timing draft</button>
      </div>
      <p id="video-span-error" role="alert" hidden></p>
      <p id="video-span-hint" class="muted" hidden></p>
    </form>
  </section>`
}

function videoSpanHasKeyDraft(layer) {
  for (const drafts of [videoKeyDrafts, videoShapeDrafts, videoHintDrafts, videoPathDrafts, videoEaseDrafts]) {
    for (const draft of drafts.values()) if (draft.id === layer.id) return true
  }
  return false
}

function syncVideoSpan(layer, span) {
  const track = $('#video-span-track')
  const details = $('#video-span-details')
  $('#video-span-row').hidden = !span
  if (!span) return
  const active = videoSpanContains(layer, videoFrame)
  const label = layer.span ? videoSpanLabel(span) : 'Full timeline'
  const last = doc.timeline.frames - 1
  const start = last && span.start ? 100 * (span.start - .5) / last : 0
  const end = last && span.end <= last ? 100 * (span.end - .5) / last : 100
  track.style.setProperty('--span-start', `${start}%`)
  track.style.setProperty('--span-end', `${end}%`)
  track.style.setProperty('--span-playhead', `${last ? 100 * videoFrame / last : 0}%`)
  track.classList.toggle('inactive', !active)
  details.textContent = `${label}${active ? '' : ' · inactive'}`
  track.setAttribute('aria-label', `${title(layer)}, ${videoSpanLabel(span)}, ${active ? 'visible interval' : 'outside interval'} at frame ${videoFrame}`)
  const form = $('[data-video-span]')
  if (!form || form.dataset.videoSpan !== layer.id) return
  $('#video-span-summary').textContent = `${label} · Frame ${videoFrame}${active ? '' : ' is outside range'}`
  const draft = videoSpanDrafts.get(layer.id), fields = draft?.fields ?? {}
  const stale = Boolean(draft && draft.revision !== doc.revision)
  const linked = linkedAudioForLayer(layer.id)
  const disabled = Boolean(lockedNodes.has(layer.id) || linked?.locked || playback || busy || drag)
  syncVideoLink(layer)
  const cut = form.closest('section').querySelector('[data-action="video-cut-open"]')
  if (cut) cut.disabled = disabled
  const hasRange = Object.hasOwn(fields, 'start') || Object.hasOwn(fields, 'end')
  const hasMove = Object.hasOwn(fields, 'move')
  const keyDraft = videoSpanHasKeyDraft(layer)
  const grouped = parents.has(layer.id)
  const canQuick = !disabled && !draft
  form.querySelector('fieldset').disabled = disabled
  $('#video-span-apply').disabled = stale || !hasRange
  form.querySelector('[data-action="video-span-trim-start"]').disabled = !canQuick || !active || videoFrame === span.start
  form.querySelector('[data-action="video-span-trim-end"]').disabled = !canQuick || !active || videoFrame + 1 === span.end
  form.querySelector('[data-action="video-span-split"]').disabled = !canQuick || !active || videoFrame === span.start || grouped || keyDraft
  const sourceRange = sequencePlacementRange(layer)
  const fullSource = layer.raster?.sequence && span.start === sourceRange.start && span.end === sourceRange.end
  form.querySelector('[data-action="video-span-clear"]').disabled = !canQuick || !layer.span || fullSource
  form.querySelector('[data-action="video-span-move"]').disabled = stale || !hasMove || keyDraft
  form.querySelector('[data-action="video-span-review"]').hidden = !stale
  form.querySelector('[data-action="video-span-discard"]').hidden = !draft
  const review = $('#video-span-review')
  review.hidden = !stale
  if (stale) review.textContent = `Project changed. Saved range is ${span.start} to ${span.end} (exclusive).`
  const hint = lockedNodes.has(layer.id) ? 'Unlock this layer to edit its timing.'
    : linked?.locked ? 'Unlock the paired clip in Audio to edit timing.'
    : keyDraft ? 'Save or discard keyframe and easing drafts before moving or splitting.'
      : grouped ? 'Only top-level layers can be split.' : ''
  $('#video-span-hint').textContent = hint
  $('#video-span-hint').hidden = !hint
}

function rememberVideoSpan(input) {
  const form = input.closest('[data-video-span]')
  if (!form || !['start', 'end', 'move'].includes(input.name)) return false
  const layer = videoLayer()
  if (!layer || !doc.timeline || layer.id !== form.dataset.videoSpan || busy || playback) return true
  const draft = videoSpanDrafts.get(layer.id) ?? {revision: Number(form.dataset.revision), fields: {}}
  const saved = videoLayerSpan(layer)
  if (draft.revision === doc.revision && input.value !== '' && input.valueAsNumber === (input.name === 'end' ? saved.end : saved.start)) {
    delete draft.fields[input.name]
  } else draft.fields[input.name] = input.value
  if (Object.keys(draft.fields).length) videoSpanDrafts.set(layer.id, draft)
  else videoSpanDrafts.delete(layer.id)
  $('#video-span-error').hidden = true
  updateVideoTransport()
  return true
}

async function editVideoSpan(action) {
  const form = $('[data-video-span]'), layer = videoLayer(), timeline = doc.timeline
  if (!form || layer?.id !== form.dataset.videoSpan || !timeline || busy || drag || playback) return
  const id = layer.id, span = videoLayerSpan(layer), draft = videoSpanDrafts.get(id)
  if (action === 'discard') {
    videoSpanDrafts.delete(id)
    panels()
    $('#video-span-start')?.focus({preventScroll: true})
    return
  }
  if (action === 'review' && draft) {
    draft.revision = doc.revision
    panels()
    $('#video-span-start')?.focus({preventScroll: true})
    return
  }
  if (lockedNodes.has(id) || linkedAudioForLayer(id)?.locked) return
  const revision = draft?.revision ?? Number(form.dataset.revision)
  if (revision !== doc.revision || (draft && !['apply', 'move'].includes(action))) return
  const set = (start, end) => ({op: 'set_span', id, start, end})
  let change, appliedFields = []
  const error = message => {
    const output = $('#video-span-error')
    if (!output) return
    output.textContent = message
    output.hidden = false
  }
  if (action === 'apply') {
    const start = form.elements.start.valueAsNumber, end = form.elements.end.valueAsNumber
    const limit = sequencePlacementRange(layer)
    if (!Number.isInteger(start) || !Number.isInteger(end) || start < limit.start || end <= start || end > limit.end) {
      error(`Enter whole frame boundaries with ${limit.start} ≤ start < end ≤ ${limit.end}.`)
      return
    }
    change = set(start, end)
    appliedFields = ['start', 'end']
  } else if (action === 'move') {
    if (videoSpanHasKeyDraft(layer)) return
    const start = form.elements.move.valueAsNumber
    if (!Number.isInteger(start) || start < 0 || start + span.end - span.start > timeline.frames) {
      error('Choose a start that keeps the whole interval inside the timeline.')
      return
    }
    change = {op: 'move_span', id, start}
    appliedFields = ['move']
  } else if (action === 'clear') {
    if (!layer.span) return
    change = {op: 'clear_span', id}
  } else {
    if (!videoSpanContains(layer, videoFrame)) return
    if (action === 'trim-start' && videoFrame > span.start) change = set(videoFrame, span.end)
    if (action === 'trim-end' && videoFrame + 1 < span.end) change = set(span.start, videoFrame + 1)
    if (action === 'split' && videoFrame > span.start && !parents.has(id) && !videoSpanHasKeyDraft(layer)) {
      change = {op: 'split_layer', id, new_id: uniqueVideoSplitId(), frame: videoFrame}
    }
  }
  if (!change) return
  let failure
  if (await apply([change], revision, message => { failure = message })) {
    if (draft) {
      for (const field of appliedFields) delete draft.fields[field]
      if (!Object.keys(draft.fields).length) videoSpanDrafts.delete(id)
      else draft.revision = doc.revision
    }
    if (mode === 'video') panels()
  } else if (mode === 'video') {
    updateVideoTransport()
    if (videoLayer()?.id === id && failure) error(failure)
  }
}

function videoInspector() {
  const saved = doc.timeline || {fps: 24, frames: 120}
  const linked = audioClips().some(clip => clip.linked_layer)
  const draft = videoSettingsDraft
  const revision = draft?.revision ?? doc.revision
  return `<section class="block video-settings">
    <h3>Timeline</h3>
    <form data-video-settings data-revision="${revision}">
      <div class="pair">
        <label class="field">FPS<input aria-label="Frames per second" type="number" name="fps" min="1" max="240" step="any" value="${escape(linked ? Number(saved.fps.toFixed(2)) : draft?.fps ?? saved.fps)}"
          ${linked ? `title="Saved frame rate: ${escape(saved.fps)} fps" disabled` : ''} required></label>
        <label class="field">Frames<input aria-label="Total frames" type="number" name="frames" min="1" max="1000000" step="1" value="${escape(draft?.frames ?? saved.frames)}" required></label>
      </div>
      <button type="submit" class="cta">${doc.timeline ? 'Apply timeline' : 'Create timeline'}</button>
      <button type="button" id="video-settings-discard" data-action="video-discard-settings" ${draft ? '' : 'hidden'}>Discard draft</button>
    </form>
    ${revision !== doc.revision ? '<p class="muted" role="status">Timeline changed while editing.</p><button type="button" data-action="video-review-settings">Use latest revision</button>' : ''}
    ${linked ? '<p id="video-linked-fps" class="muted">Unlink all paired clips to change the frame rate.</p>' : ''}
    <p class="muted">Animation is shown here. Draw, Canvas, and Photo show the original artwork.</p>
  </section>${videoSpanInspector()}<div id="video-key-panel">${videoKeyInspector()}</div>`
}

const videoMotionProperties = ['rotation', 'scale_x', 'scale_y', 'anchor_x', 'anchor_y']
const videoScalarProperties = ['x', 'y', 'opacity', ...videoMotionProperties]
const videoProperties = [...videoScalarProperties, 'shape']
const videoPropertyLabels = {
  x: 'X position', y: 'Y position', opacity: 'Opacity %', rotation: 'Rotation °',
  scale_x: 'Scale X %', scale_y: 'Scale Y %', anchor_x: 'Anchor X', anchor_y: 'Anchor Y', shape: 'Shape tween',
}
const videoPercentKeys = new Set(['opacity', 'scale_x', 'scale_y'])
const videoKeyDrafts = new Map()
let videoMotionOpen = false

const videoShapeKinds = {rectangle: 'Rectangle', ellipse: 'Ellipse', path: 'Path'}
const videoShapeLimit = 4294967295
const videoShapeDrafts = new Map()
let videoShapeOpen = false
window.addEventListener('beforeunload', event => {
  if (!videoShapeDrafts.size && !videoHintDrafts.size) return
  event.preventDefault()
  event.returnValue = ''
})

function isUnpaintedVideoClip(layer) {
  return layer.fill === 'none' && groups.get(parents.get(layer.id))?.clip === layer.id
}

function canVideoShape(layer) {
  return layer && Object.hasOwn(videoShapeKinds, layer.kind) && !layer.typography && !layer.gradient
}

function currentVideoShapeDraft(layer) {
  return layer && layer.id === videoLayer()?.id && videoShapeDrafts.get(videoKeyId(layer.id, videoFrame))
}

function sampleVideoShape(layer, previewEasing = false) {
  const points = videoChannels.get(layer.id)?.[videoProperties.indexOf('shape')]
  if (!points?.length) return null
  let first = 0, last = points.length - 1
  if (videoFrame <= points[first][0]) return points[first][1]
  if (videoFrame >= points[last][0]) return points[last][1]
  while (last - first > 1) {
    const mid = (first + last) >> 1
    if (points[mid][0] <= videoFrame) first = mid
    else last = mid
  }
  const [from, a, saved] = points[first], [to, b] = points[last]
  if (videoFrame === from) return a
  const curve = previewEasing ? videoEasePreview(layer, 'shape', from, to, saved) : saved
  if (curve === 'hold') return a
  const time = (videoFrame - from) / (to - from), t = videoEasedTime(curve, time) ?? time
  const mix = (x, y) => x === y ? x : x * (1 - t) + y * t
  const fill = '#' + [1, 3, 5].map(i => Math.round(mix(parseInt(a.fill.slice(i, i + 2), 16),
    parseInt(b.fill.slice(i, i + 2), 16))).toString(16).padStart(2, '0')).join('')
  const width = mix(a.width, b.width), height = mix(a.height, b.height)
  const segment = videoShapeSegments.get(layer.id)?.get(from)
  if (!segment || segment.to !== to) {
    return a.kind === b.kind && a.kind !== 'path' ? {kind: a.kind, width, height, fill} : a
  }
  const pointsAtTime = segment.a.map((value, i) => mix(value, segment.b[i]))
  const commands = [`M${pointsAtTime[0]} ${pointsAtTime[1]}`]
  for (let i = 2; i < pointsAtTime.length; i += 6) commands.push('C' + pointsAtTime.slice(i, i + 6).join(' '))
  return {kind: 'path', width, height, fill, d: commands.join(' ') + ' Z'}
}

function videoShapeBase(layer) {
  const {kind, width, height} = layer
  const fill = gradientColor.test(layer.fill) ? colorForPicker(layer.fill) : '#000000'
  const shape = {kind, width, height, fill}
  if (kind === 'path') {
    const [sx, sy] = pathScale(layer)
    shape.d = sx === 1 && sy === 1 ? layer.d : segmentsOf(layer.d).map(({command, points}) =>
      [command, ...points.flatMap(([x, y]) => [x * sx, y * sy])].join(' ')).join(' ')
  }
  return shape
}

const validVideoShapeDimension = value => Number.isFinite(value) && value > 0 && value <= videoShapeLimit

function videoShapeDraftValues(layer, draft) {
  const saved = sampleVideoShape(layer) ?? videoShapeBase(layer)
  const shape = {...saved, ...draft?.fields}
  if (shape.kind !== 'path' || !draft) return shape
  const width = Number(shape.width), height = Number(shape.height)
  if (!validVideoShapeDimension(width) || !validVideoShapeDimension(height)) {
    shape.d = draft.lastPath ?? shape.d
    return shape
  }
  const basis = draft.pathBasis ?? saved
  const sx = Object.hasOwn(draft.fields, 'width') && validVideoShapeDimension(Number(basis.width)) ? width / basis.width : 1
  const sy = Object.hasOwn(draft.fields, 'height') && validVideoShapeDimension(Number(basis.height)) ? height / basis.height : 1
  if ((sx !== 1 || sy !== 1) && basis.d === shape.d) {
    const tokens = videoShapePathTokens(basis.d)
    if (tokens) {
      let axis = 0
      shape.d = tokens.map(token => {
        if (Object.hasOwn(pathArity, token)) { axis = 0; return token }
        return Number(token) * (axis++ % 2 ? sy : sx)
      }).join(' ')
    }
  }
  return shape
}

function videoShapePathTokens(d = '') {
  if (d.length > 16384 || d.replace(pathTokens, '').replace(/[ ,\t\n\r]/g, '')) return null
  const tokens = d.match(pathTokens) ?? []
  if (tokens[0] !== 'M' || tokens.at(-1) !== 'Z') return null
  let commands = 0, segments = 0, i = 0, start, last
  while (i < tokens.length) {
    const cmd = tokens[i++], count = pathArity[cmd]
    if (count === undefined || cmd === 'M' && i !== 1 || cmd === 'Z' && i !== tokens.length) return null
    const points = []
    for (let n = 0; n < count; n++) {
      const point = [Number(tokens[i++]), Number(tokens[i++])]
      if (!point.every(value => Number.isFinite(value) && Math.abs(value) <= videoShapeLimit)) return null
      points.push(point)
    }
    if (++commands > 130) return null
    if (cmd === 'M') start = points[0]
    else {
      if (cmd === 'Z') points.push(start)
      if (points.some(([x, y]) => x !== last[0] || y !== last[1]) && ++segments > 128) return null
    }
    last = points.at(-1)
  }
  return segments && commands >= 3 ? tokens : null
}

function videoShapePayload(shape) {
  const width = Number(shape.width), height = Number(shape.height)
  if (!Object.hasOwn(videoShapeKinds, shape.kind) || !/^#[0-9a-f]{6}$/i.test(shape.fill) ||
    ![width, height].every(validVideoShapeDimension)) return null
  const result = {kind: shape.kind, width, height, fill: shape.fill}
  if (shape.kind === 'path') {
    const tokens = videoShapePathTokens(shape.d)
    if (!tokens) return null
    result.d = tokens.join(' ')
  }
  return result
}

function videoShapePathExample(width, height) {
  const w = Number(width), h = Number(height)
  const x = Number.isFinite(w) && w > 0 ? w : 64
  const y = Number.isFinite(h) && h > 0 ? h : 48
  return `M${x / 2} 0 L${x} ${y / 2} L${x / 2} ${y} L0 ${y / 2} Z`
}

function videoShapeInspector(layer, keyframe) {
  if (!canVideoShape(layer)) return ''
  const draft = currentVideoShapeDraft(layer), shape = videoShapeDraftValues(layer, draft)
  const saving = playback || layer.locked
  const stale = draft && draft.revision !== doc.revision
  const valid = videoShapePayload(shape)
  const compared = keyframe?.shape ?? (sampleVideoShape(layer) || videoShapeBase(layer))
  return `<details class="video-shape" ${videoShapeOpen ? 'open' : ''}>
    <summary>Shape tween <span id="video-shape-badge">${keyframe?.shape ? 'Keyed' : draft ? 'Draft' : ''}</span></summary>
    <form data-video-shape="${escape(layer.id)}" data-frame="${videoFrame}" data-revision="${draft?.revision ?? doc.revision}" novalidate>
      <fieldset ${saving ? 'disabled' : ''}>
        <div class="video-shape-paint">
          <label>Shape<select id="video-shape-kind" name="kind">${Object.entries(videoShapeKinds).map(([kind, label]) =>
            `<option value="${kind}" ${shape.kind === kind ? 'selected' : ''}>${label}</option>`).join('')}</select></label>
          <label for="video-shape-fill">Fill<input id="video-shape-fill" name="fill" type="color" value="${escape(shape.fill)}"></label>
        </div>
        ${isUnpaintedVideoClip(layer) ? '<p class="muted">This clip stays unpainted. Set its base fill to show the saved key colors.</p>' : ''}
        <div class="pair video-shape-dimensions">
          <label class="field">Width<input id="video-shape-width" name="width" type="number"
            step="any" min="0" max="${videoShapeLimit}" value="${escape(shape.width)}" required></label>
          <label class="field">Height<input id="video-shape-height" name="height" type="number"
            step="any" min="0" max="${videoShapeLimit}" value="${escape(shape.height)}" required></label>
        </div>
        ${shape.kind === 'path' ? `<label class="video-shape-path">Path data
          <textarea id="video-shape-path" name="d" rows="3" maxlength="16384" spellcheck="false"
            aria-describedby="video-shape-path-help">${escape(shape.d ?? '')}</textarea></label>
          <p class="muted" id="video-shape-path-help">Use one closed path in local pixels with absolute M, L, Q, C and Z commands. Changing Width or Height scales the coordinates.</p>` : ''}
        <div class="video-shape-source">
          <button type="button" data-action="video-shape-base">Use original shape</button>
          <button type="button" data-action="video-shape-sample">Use sampled shape</button>
          ${(videoChannels.get(layer.id)?.at(-1).length ?? 0) >= 2 ? '<button type="button" data-action="video-shape-easing">Tween easing</button>' : ''}
        </div>
        <div class="video-key-actions">
          <button type="submit" id="video-shape-save" class="cta" ${stale || !valid ? 'disabled' : ''}>${keyframe?.shape ? 'Save shape key' : 'Add shape key'}</button>
          <button type="button" id="video-shape-discard" data-action="video-shape-discard" ${draft ? '' : 'hidden'}>Discard draft</button>
          ${keyframe?.shape ? `<button type="button" id="video-shape-remove" data-action="video-shape-remove" ${draft ? 'disabled' : ''}>Remove shape key</button>` : ''}
        </div>
        <p class="muted" id="video-shape-preview-note" ${draft && !stale && valid ? '' : 'hidden'}>Draft preview. Playback and export use saved keys.</p>
        <p class="video-ease-error" id="video-shape-problem" role="status" ${valid ? 'hidden' : ''}>Enter positive dimensions and valid closed path data.</p>
      </fieldset>
      ${stale ? `<p class="muted" role="status">The project changed. Saved ${keyframe?.shape ? 'key' : 'sample'}:
        ${videoShapeKinds[compared.kind]}, ${escape(compared.width)} × ${escape(compared.height)}, ${escape(compared.fill)}.</p>
        <button type="button" id="video-shape-review" data-action="video-shape-review" ${saving ? 'disabled' : ''}>Review latest</button>` : ''}
    </form>
  </details>`
}

function videoShapeFormLayer(form) {
  const layer = doc && videoLayer()
  if (mode !== 'video' || !doc.timeline || !canVideoShape(layer) || layer.locked || playback || busy || drag ||
    form?.dataset.videoShape !== layer.id || Number(form.dataset.frame) !== videoFrame) return null
  return layer
}

function rememberVideoShape(input) {
  const form = input.closest('[data-video-shape]')
  if (!form) return false
  const layer = videoShapeFormLayer(form)
  if (!layer || !['kind', 'fill', 'width', 'height', 'd'].includes(input.name)) return true
  const id = videoKeyId(layer.id, videoFrame)
  const draft = videoShapeDrafts.get(id) ?? {id: layer.id, frame: videoFrame, revision: Number(form.dataset.revision), fields: {}}
  const old = videoShapeDraftValues(layer, draft)
  draft.fields[input.name] = input.value
  if (input.name === 'kind' && input.value === 'path' && !old.d) {
    draft.fields.d = videoShapePathExample(old.width, old.height)
    draft.pathBasis = {d: draft.fields.d, width: Number(old.width), height: Number(old.height)}
    draft.lastPath = draft.fields.d
  } else if (input.name === 'd') {
    draft.pathBasis = {d: input.value, width: Number(old.width), height: Number(old.height)}
    draft.lastPath = input.value
  } else if (old.kind === 'path' && ['width', 'height'].includes(input.name)) {
    draft.lastPath = old.d
    if (draft.pathBasis && !validVideoShapeDimension(draft.pathBasis[input.name]) && validVideoShapeDimension(input.valueAsNumber)) {
      draft.pathBasis[input.name] = input.valueAsNumber
    }
  }
  const next = videoShapeDraftValues(layer, draft)
  videoShapeDrafts.set(id, draft)
  if (input.name === 'kind') renderVideoKeys()
  else {
    const path = $('#video-shape-path')
    if (path && ['width', 'height'].includes(input.name) && path.value !== next.d) path.value = next.d ?? ''
    const valid = Boolean(videoShapePayload(next))
    const stale = draft.revision !== doc.revision
    $('#video-shape-save').disabled = !valid || stale
    $('#video-shape-discard').hidden = false
    if ($('#video-shape-remove')) $('#video-shape-remove').disabled = true
    $('#video-shape-problem').hidden = valid
    $('#video-shape-preview-note').hidden = !valid || stale
    if (!$('#video-shape-badge').textContent) $('#video-shape-badge').textContent = 'Draft'
  }
  draw()
  return true
}

async function videoShapeAction(action, control) {
  const form = control.closest('[data-video-shape]'), layer = videoShapeFormLayer(form)
  if (!layer) return
  const id = videoKeyId(layer.id, videoFrame), draft = videoShapeDrafts.get(id)
  if (action === 'video-shape-easing') {
    videoEaseChannels.set(layer.id, 'shape')
    const details = $('.video-easing')
    if (details) details.open = true
    renderVideoKeys()
    const easingControl = $('#video-easing-preset') || $('#video-easing-channel')
    easingControl?.focus()
    return
  }
  if (action === 'video-shape-remove') {
    if (draft || Number(form.dataset.revision) !== doc.revision) return
    await apply([{op: 'remove_key', id: layer.id, frame: videoFrame, property: 'shape'}], doc.revision)
  } else if (action === 'video-shape-discard') videoShapeDrafts.delete(id)
  else if (action === 'video-shape-review' && draft) draft.revision = doc.revision
  else if (action === 'video-shape-base' || action === 'video-shape-sample') {
    const shape = action === 'video-shape-sample' ? sampleVideoShape(layer) ?? videoShapeBase(layer) : videoShapeBase(layer)
    videoShapeDrafts.set(id, {id: layer.id, frame: videoFrame, revision: draft?.revision ?? Number(form.dataset.revision),
      fields: {...shape}, pathBasis: shape.kind === 'path' ? shape : undefined})
  }
  if (mode === 'video') {
    renderVideoKeys()
    draw()
    const next = $('#video-shape-save:enabled') || $('#video-shape-kind:enabled')
    next?.focus({preventScroll: true})
  }
}

async function applyVideoShape(form) {
  const layer = videoShapeFormLayer(form), revision = Number(form.dataset.revision)
  if (!layer || revision !== doc.revision) return
  const id = videoKeyId(layer.id, videoFrame)
  const pending = currentVideoShapeDraft(layer)
  const shape = videoShapePayload(videoShapeDraftValues(layer, pending))
  if (!shape) return
  const draft = pending ?? {id: layer.id, frame: videoFrame, revision, fields: {...shape}}
  videoShapeDrafts.set(id, draft)
  form.querySelector('fieldset').disabled = true
  if (await apply([{op: 'set_key', id: layer.id, frame: videoFrame, shape}], revision)
    && videoShapeDrafts.get(id) === draft) videoShapeDrafts.delete(id)
  if (mode === 'video') {
    renderVideoKeys()
    draw()
    $('#video-shape-save:enabled')?.focus({preventScroll: true})
  }
}

const videoHintsMax = 26
const videoHintSelection = new Map(), videoHintDrafts = new Map()
let videoHintsOpen = false

function videoHintKeys(layer) {
  return canVideoShape(layer) ? layer.keyframes?.filter(key => key.shape) ?? [] : []
}

function videoHintSpan(layer) {
  const keys = doc?.timeline ? videoHintKeys(layer) : []
  if (keys.length < 2) return null
  const following = keys.findIndex(key => key.frame > videoFrame)
  const index = following < 0 ? keys.length - 2 : Math.max(0, following - 1)
  const from = keys[index], to = keys[index + 1]
  return {from, to, keys, id: videoKeyId(layer.id, from.frame), hints: from.hints ?? []}
}

const hintLetter = index => String.fromCharCode(97 + index)
const hintFingerprint = span => JSON.stringify([span.from.shape, span.to.frame, span.to.shape, span.hints])

function videoHintChoice(span) {
  const selection = videoHintSelection.get(span.id)
  return {index: Math.max(0, Math.min(selection?.index ?? 0, span.hints.length - 1)), side: selection?.side ?? 'start'}
}

function videoHintPreview(key, side, hints, choice, disabled) {
  const shape = key.shape, title = side === 'start' ? 'Start' : 'End'
  const segments = shape.kind === 'path' ? segmentsOf(shape.d) : []
  const xs = [0, shape.width], ys = [0, shape.height]
  for (const {points} of segments) {
    for (const [x, y] of points) { xs.push(x); ys.push(y) }
  }
  const x = Math.min(...xs), y = Math.min(...ys)
  const w = Math.max(...xs) - x, h = Math.max(...ys) - y
  const size = Math.max(w, h), unit = Math.min(74 / (w / size), 58 / (h / size))
  const padX = (100 - w / size * unit) / 2, padY = (82 - h / size * unit) / 2
  const project = ([px, py]) => [padX + (px - x) / size * unit, padY + (py - y) / size * unit]
  const [left, top] = project([0, 0]), width = shape.width / size * unit, height = shape.height / size * unit
  const outline = shape.kind === 'path'
    ? `<path vector-effect="non-scaling-stroke" d="${segments.map(({command, points}) => [command, ...points.flatMap(project)].join(' ')).join(' ')}"/>`
    : shape.kind === 'ellipse' ? `<ellipse vector-effect="non-scaling-stroke" cx="${left + width / 2}" cy="${top + height / 2}" rx="${width / 2}" ry="${height / 2}"/>`
      : `<rect vector-effect="non-scaling-stroke" x="${left}" y="${top}" width="${width}" height="${height}"/>`
  const markers = hints.map((hint, index) => {
    const point = hint[side]
    if (!point) return ''
    const selected = index === choice.index ? ' class="on"' : ''
    const [cx, cy] = project(point)
    return `<g${selected} data-hint-index="${index}" transform="translate(${cx} ${cy})">
      <circle r="8" vector-effect="non-scaling-stroke"/>
      <text dy=".35em" text-anchor="middle" font-size="12">${hintLetter(index).toUpperCase()}</text>
    </g>`
  }).join('')
  return `<button class="video-hint-preview ${choice.side === side ? 'on' : ''}" type="button" id="video-hint-preview-${side}"
    data-action="video-hint-point" data-side="${side}" aria-label="${title} shape, frame ${key.frame}"
    aria-description="Click near the contour to place a point. Press Enter to edit coordinates." ${disabled ? 'disabled' : ''}>
    <span>${title} · ${key.frame}</span>
    <svg aria-hidden="true" viewBox="0 0 100 82" data-origin-x="${x}" data-origin-y="${y}"
      data-pad-x="${padX}" data-pad-y="${padY}" data-size="${size}" data-unit="${unit}">
      <g class="video-hint-outline" fill="${escape(shape.fill)}">${outline}</g>
      <g class="video-hint-markers">${markers}</g>
    </svg>
  </button>`
}

function videoHintPoint(span, index, side) {
  const endpoint = side === 'start' ? span.from : span.to
  return span.hints[index]?.[side] ?? [endpoint.shape.width / 2, endpoint.shape.height / 2]
}

const displayHintCoordinate = value => String(Number(value.toPrecision(5)))

function videoHintsInspector(layer) {
  const span = videoHintSpan(layer)
  if (!span) return ''
  const {from, to, keys, hints} = span
  const active = hints.filter(hint => hint.start && hint.end).length
  const draft = videoHintDrafts.get(span.id)
  const choice = draft ? {index: draft.index, side: draft.side} : videoHintChoice(span)
  const disabled = Boolean(layer.locked || playback)
  const stale = draft && draft.revision !== doc.revision
  const canReview = stale && draft.fingerprint === hintFingerprint(span)
  const selected = hints[choice.index]
  const [savedX, savedY] = videoHintPoint(span, choice.index, choice.side)
  const x = draft?.x ?? displayHintCoordinate(savedX)
  const y = draft?.y ?? displayHintCoordinate(savedY)
  const count = hints.length
  const placement = selected
    ? (selected.start && selected.end ? 'Both points placed.' : selected.start ? 'Place the end point.' : selected.end ? 'Place the start point.' : 'Place both points.')
    : 'Add a hint to match points on the two outlines.'
  return `<details class="video-shape-hints" ${videoHintsOpen ? 'open' : ''}>
    <summary>Shape hints <span>${count ? `${active}/${count} active` : ''}</span></summary>
    <form data-video-hints="${escape(layer.id)}" data-from="${from.frame}" data-to="${to.frame}"
      data-revision="${draft?.revision ?? doc.revision}" novalidate>
      <p class="muted">Pair points on the start and end outlines to guide the tween. Points snap to the contour.</p>
      <fieldset ${disabled ? 'disabled' : ''}>
        <label class="video-hint-segment">Span
          <select id="video-hint-span" name="span">${keys.slice(0, -1).map((key, index) =>
            `<option value="${key.frame}" ${key.frame === from.frame ? 'selected' : ''}>Frames ${key.frame} → ${keys[index + 1].frame}</option>`).join('')}</select>
        </label>
        <div class="video-hint-previews">
          ${videoHintPreview(from, 'start', hints, choice, disabled || !selected || Boolean(draft))}
          ${videoHintPreview(to, 'end', hints, choice, disabled || !selected || Boolean(draft))}
        </div>
        <div class="video-hint-actions">
          <button type="button" id="video-hint-add" data-action="video-hint-add" ${count >= videoHintsMax || draft ? 'disabled' : ''}>Add hint</button>
          ${count ? `<label class="video-hint-pick"><span>Hint</span><select id="video-hint-select" name="hint" ${draft ? 'disabled' : ''}>
            ${hints.map((hint, index) => `<option value="${index}" ${index === choice.index ? 'selected' : ''}>${hintLetter(index).toUpperCase()}${hint.start && hint.end ? ' · Active' : ' · Pending'}</option>`).join('')}
          </select></label>` : ''}
        </div>
        <p class="muted" id="video-hint-placement" role="status">${placement}</p>
        ${selected || draft ? `<div class="video-hint-numeric">
          <label>Point<select id="video-hint-side" name="side" ${draft ? 'disabled' : ''}>
            <option value="start" ${choice.side === 'start' ? 'selected' : ''}>Start</option>
            <option value="end" ${choice.side === 'end' ? 'selected' : ''}>End</option>
          </select></label>
          <label>X<input id="video-hint-x" name="x" type="number" step="any" required value="${escape(x)}"></label>
          <label>Y<input id="video-hint-y" name="y" type="number" step="any" required value="${escape(y)}"></label>
        </div>
        <p class="muted video-hint-coordinates">Coordinates are in the shape’s local pixels.</p>
        <div class="video-hint-actions">
          <button type="submit" id="video-hint-place" class="cta" ${stale || !selected ? 'disabled' : ''}>Place point</button>
          <button type="button" id="video-hint-discard" data-action="video-hint-discard" ${draft ? '' : 'hidden'}>Discard coordinates</button>
          <button type="button" id="video-hint-remove" data-action="video-hint-remove" aria-label="Remove hint" ${draft || !selected ? 'disabled' : ''}>Remove</button>
          <button type="button" id="video-hint-clear" data-action="video-hint-clear" ${draft || !count ? 'disabled' : ''}>Clear all</button>
        </div>` : ''}
      </fieldset>
      ${stale ? `<p class="muted" role="status">${canReview ? 'The project changed. Review this pair before placing your coordinates.'
        : 'The keys or hints changed. Discard these coordinates to avoid moving a different point.'}</p>
        ${canReview ? '<button type="button" id="video-hint-review" data-action="video-hint-review">Review latest</button>' : ''}` : ''}
      <p id="video-hint-error" class="video-ease-error" role="alert" hidden></p>
    </form>
  </details>`
}

function videoHintFormTarget(form) {
  const layer = mode === 'video' && doc.timeline ? videoLayer() : null
  const span = layer && videoHintSpan(layer)
  if (!span || layer.locked || playback || busy || drag || layer.id !== form?.dataset.videoHints ||
    span.from.frame !== Number(form.dataset.from) || span.to.frame !== Number(form.dataset.to)) return null
  return {layer, span}
}

function rememberVideoHints(input) {
  const form = input.closest('[data-video-hints]')
  if (!form) return false
  const target = videoHintFormTarget(form)
  if (!target) return true
  const {span} = target, choice = videoHintChoice(span)
  if (input.name === 'span') {
    seekVideo(Number(input.value))
    $('#video-hint-span')?.focus({preventScroll: true})
    return true
  }
  if (input.name === 'hint' || input.name === 'side') {
    if (videoHintDrafts.has(span.id)) return true
    if (input.name === 'hint') choice.index = Number(input.value)
    else choice.side = input.value
    videoHintSelection.set(span.id, choice)
    videoHintFocus(input.id)
    return true
  }
  if (input.name !== 'x' && input.name !== 'y') return true
  let draft = videoHintDrafts.get(span.id)
  if (!draft) {
    draft = {...choice, id: target.layer.id, frame: span.from.frame,
      fingerprint: hintFingerprint(span), revision: Number(form.dataset.revision)}
    videoHintDrafts.set(span.id, draft)
  }
  draft[input.name] = input.value
  for (const field of ['add', 'select', 'side', 'remove', 'clear', 'preview-start', 'preview-end']) {
    const control = $('#video-hint-' + field)
    if (control) control.disabled = true
  }
  $('#video-hint-discard').hidden = false
  $('#video-hint-place').disabled = draft.revision !== doc.revision || !validVideoHintPoint(form)
  $('#video-hint-error').hidden = true
  return true
}

function validVideoHintPoint(form) {
  return [form.elements.x, form.elements.y].every(input => input?.value && Number.isFinite(input.valueAsNumber))
}

function videoHintFocus(id) {
  renderVideoKeys()
  const focus = $('#' + id)
  if (focus && !focus.disabled) focus.focus({preventScroll: true})
  else ($('.video-shape-hints > summary'))?.focus({preventScroll: true})
}

async function applyVideoHint(form, change, focus, selection) {
  const target = videoHintFormTarget(form), revision = Number(form?.dataset.revision)
  if (!target) return
  const {layer, span} = target
  if (revision !== doc.revision) { say('The saved hints changed. Review the latest pair.'); videoHintFocus(focus); return }
  let failure
  form.querySelector('fieldset').disabled = true
  const saved = await apply([{...change, id: layer.id, frame: span.from.frame}], revision, message => { failure = message })
  if (saved) {
    videoHintDrafts.delete(span.id)
    videoHintSelection.set(span.id, selection)
  }
  if (mode !== 'video' || videoHintSpan(videoLayer())?.id !== span.id) {
    if (failure) say(failure)
    return
  }
  videoHintFocus(focus)
  const error = $('#video-hint-error')
  if (failure && error) { error.textContent = failure; error.hidden = false }
}

function videoHintAction(action, control, event) {
  const form = control.closest('[data-video-hints]')
  const target = videoHintFormTarget(form)
  if (!target) return
  const {span} = target, choice = videoHintChoice(span), draft = videoHintDrafts.get(span.id)
  if (action === 'video-hint-discard' || action === 'video-hint-review') {
    if (!draft) return
    if (action === 'video-hint-discard') videoHintDrafts.delete(span.id)
    else if (draft.fingerprint === hintFingerprint(span)) draft.revision = doc.revision
    videoHintFocus('video-hint-x')
    return
  }
  if (draft) return
  if (action === 'video-hint-add' && span.hints.length < videoHintsMax) {
    applyVideoHint(form, {op: 'add_hint'}, 'video-hint-preview-start', {index: span.hints.length, side: 'start'})
    return
  }
  const hint = span.hints[choice.index]
  if (!hint) return
  const letter = hintLetter(choice.index)
  if (action === 'video-hint-remove') {
    applyVideoHint(form, {op: 'remove_hint', hint: letter}, 'video-hint-add', choice)
  } else if (action === 'video-hint-clear') {
    applyVideoHint(form, {op: 'clear_hints'}, 'video-hint-add', {index: 0, side: 'start'})
  } else if (action === 'video-hint-point') {
    const side = control.dataset.side
    if (!event.detail) {
      videoHintSelection.set(span.id, {...choice, side})
      videoHintFocus('video-hint-x')
      return
    }
    const marker = event.target.closest('[data-hint-index]')
    const index = marker ? Number(marker.dataset.hintIndex) : choice.index
    if (index !== choice.index && span.hints[index]) {
      videoHintSelection.set(span.id, {index, side})
      videoHintFocus('video-hint-preview-' + side)
      return
    }
    const svg = control.querySelector('svg'), matrix = svg.getScreenCTM()
    if (!matrix) return
    const point = new DOMPoint(event.clientX, event.clientY).matrixTransform(matrix.inverse())
    const {originX, originY, padX, padY, size, unit} = svg.dataset
    const x = Number(originX) + (point.x - padX) / unit * size
    const y = Number(originY) + (point.y - padY) / unit * size
    if (!Number.isFinite(x) || !Number.isFinite(y)) return
    const other = side === 'start' ? 'end' : 'start'
    const next = hint[other] ? side : other
    applyVideoHint(form, {op: 'move_hint', hint: letter, side, x, y}, 'video-hint-preview-' + next, {...choice, side: next})
  }
}

function submitVideoHint(form) {
  const target = videoHintFormTarget(form)
  if (!target || !validVideoHintPoint(form)) return
  const {span} = target, draft = videoHintDrafts.get(span.id)
  const {index, side} = draft ?? videoHintChoice(span)
  if (!span.hints[index] || draft && draft.fingerprint !== hintFingerprint(span)) return
  const [savedX, savedY] = videoHintPoint(span, index, side)
  const x = draft?.x === undefined ? savedX : form.elements.x.valueAsNumber
  const y = draft?.y === undefined ? savedY : form.elements.y.valueAsNumber
  applyVideoHint(form, {op: 'move_hint', hint: hintLetter(index), side, x, y}, 'video-hint-x', {index, side})
}

const videoKeyId = (layerId, frame) => layerId + ':' + frame
function currentVideoKeyDraft() {
  const layer = videoLayer()
  return layer && videoKeyDrafts.get(videoKeyId(layer.id, videoFrame))
}

function videoChannelValue(layer, property) {
  if (layer[property] !== undefined) return layer[property]
  if (property === 'anchor_x') return layer.width / 2
  if (property === 'anchor_y') return layer.height / 2
  return property === 'rotation' ? 0 : 1
}

function videoFieldValue(value, property) {
  return videoPercentKeys.has(property) ? Number((value * 100).toPrecision(15)) : value
}

function videoValueFromField(value, property) {
  if (value === '' || !Number.isFinite(Number(value))) return null
  const number = Number(value)
  if (property === 'opacity' && (number < 0 || number > 100)) return null
  return videoPercentKeys.has(property) ? number / 100 : number
}

const videoEaseDrafts = new Map(), videoEaseChannels = new Map()
let videoEaseOpen = false
const videoEasePresets = {
  linear: ['Linear'],
  hold: ['Hold'],
  'ease-in': ['Ease in', [1 / 3, 0, 5 / 6, 5 / 6]],
  'ease-out': ['Ease out', [1 / 6, 1 / 6, 2 / 3, 1]],
  'ease-in-out': ['Ease in and out', [1 / 3, 0, 2 / 3, 1]],
  custom: ['Custom curve'],
}
const videoEaseHandleNames = ['x1', 'y1', 'x2', 'y2']
const videoLinearHandles = [1 / 3, 1 / 3, 2 / 3, 2 / 3]
const videoEaseId = (id, property, from) => `${id}:${property}:${from}`
const videoCurveControls = curve => Array.isArray(curve) ? curve : videoEasePresets[curve]?.[1]

function videoCubic(time, a, b) {
  const u = 1 - time
  return time * (3 * u * (u * a + time * b) + time * time)
}

function videoEasedTime(curve, time) {
  if (curve === 'hold') return time === 1 ? 1 : 0
  const coords = videoCurveControls(curve)
  if (!coords) return null
  const [x1, y1, x2, y2] = coords
  if (x1 === y1 && x2 === y2) return null
  if (time === 0 || time === 1) return time
  let low = 0, high = 1
  for (let iteration = 0; iteration < 52; iteration++) {
    const mid = (low + high) * .5
    const x = videoCubic(mid, x1, x2)
    if (x === time) return videoCubic(mid, y1, y2)
    if (x < time) low = mid
    else high = mid
  }
  return videoCubic((low + high) * .5, y1, y2)
}

function videoEaseProperty(layer) {
  const prior = videoEaseChannels.get(layer.id)
  return (prior !== 'shape' || canVideoShape(layer) ? prior : null) ?? videoProperties.find((key, index) =>
    (key !== 'shape' || canVideoShape(layer)) && (videoChannels.get(layer.id)?.[index].length ?? 0) >= 2) ?? 'x'
}

function videoEaseSegment(layer, property) {
  const points = videoChannels.get(layer.id)?.[videoProperties.indexOf(property)]
  if (!points || points.length < 2 || videoFrame < points[0][0] || videoFrame > points.at(-1)[0]) return null
  let first = 0, last = points.length - 1
  while (last - first > 1) {
    const middle = (first + last) >> 1
    if (points[middle][0] <= videoFrame) first = middle
    else last = middle
  }
  return {id: layer.id, property, from: points[first][0], to: points[last][0], curve: points[first][2] || 'linear'}
}

function videoEaseDraftCurve(draft) {
  if (draft.mode !== 'custom') return draft.mode
  const controls = draft.handles.map(Number)
  return controls.every((value, i) => draft.handles[i] !== '' && Number.isFinite(value) && value >= 0 && value <= 1)
    ? controls : null
}

function videoEasePreview(layer, property, from, to, saved) {
  if (playback || layer.id !== doc.selection) return saved
  const draft = videoEaseDrafts.get(videoEaseId(layer.id, property, from))
  if (draft?.revision !== doc.revision || draft.to !== to) return saved
  return videoEaseDraftCurve(draft) ?? saved
}

function videoCurveGraphic(curve, time) {
  const controls = videoCurveControls(curve)
  const x = value => 20 + value * 104, y = value => 69 - value * 59
  const chartPoint = (a, b) => `${x(a)} ${y(b)}`
  const progress = videoEasedTime(curve, time) ?? time
  const path = curve === 'hold' ? 'M20 69 H124 V10'
    : controls ? `M20 69 C${chartPoint(controls[0], controls[1])} ${chartPoint(controls[2], controls[3])} 124 10`
      : 'M20 69 L124 10'
  const guides = controls && curve && Array.isArray(curve) ? `
    <path class="video-curve-handles" d="M20 69 L${chartPoint(controls[0], controls[1])} M124 10 L${chartPoint(controls[2], controls[3])}"/>
    <circle class="video-curve-control" cx="${x(controls[0])}" cy="${y(controls[1])}" r="2"/>
    <circle class="video-curve-control" cx="${x(controls[2])}" cy="${y(controls[3])}" r="2"/>` : ''
  return `<svg viewBox="0 0 132 85" role="img" aria-label="Easing curve showing time and progress">
    <path class="video-curve-axes" d="M20 10 V69 H124"/>
    <path class="video-curve-baseline" d="M20 69 L124 10"/>
    ${guides}<path class="video-curve-plot" d="${path}"/>
    ${!playback ? `<circle class="video-curve-playhead" cx="${x(time)}" cy="${y(progress)}" r="3"/>` : ''}
    <text x="14" y="12" text-anchor="end">1</text><text x="14" y="71" text-anchor="end">0</text>
    <text x="124" y="80" text-anchor="end">Time</text>
  </svg>`
}

function videoEasingInspector(layer) {
  const property = videoEaseProperty(layer), segment = videoEaseSegment(layer, property)
  const channel = `<label class="video-easing-field" for="video-easing-channel">Channel
    <select id="video-easing-channel" ${playback ? 'disabled' : ''}>
      ${videoProperties.filter(key => key !== 'shape' || canVideoShape(layer)).map(key => `<option value="${key}" ${key === property ? 'selected' : ''}>${videoPropertyLabels[key]}</option>`).join('')}
    </select></label>`
  if (!segment) return `<details class="video-easing" ${videoEaseOpen ? 'open' : ''}>
    <summary>Easing</summary>${channel}<p class="muted">Move between two keys on this channel to edit their easing.</p>
  </details>`
  const draft = videoEaseDrafts.get(videoEaseId(layer.id, property, segment.from))
  const changedEnd = draft && draft.to !== segment.to
  const stale = draft && (draft.revision !== doc.revision || changedEnd)
  const intended = draft ? videoEaseDraftCurve(draft) : segment.curve
  const curve = stale ? segment.curve : intended ?? segment.curve
  const mode = draft?.mode ?? (Array.isArray(segment.curve) ? 'custom' : segment.curve)
  const handles = draft?.handles ?? (videoCurveControls(segment.curve) || videoLinearHandles)
  return `<details class="video-easing" ${videoEaseOpen ? 'open' : ''}>
    <summary>Easing</summary>${channel}
    <form data-video-easing="${layer.id}" data-property="${property}" data-from="${segment.from}" data-to="${segment.to}"
      data-revision="${draft?.revision ?? doc.revision}" novalidate>
      <p class="muted" id="video-easing-segment">Frame ${segment.from} → ${segment.to}</p>
      <fieldset ${playback || layer.locked ? 'disabled' : ''}>
        <label class="video-easing-field" for="video-easing-preset">Curve<select id="video-easing-preset" name="preset">
          ${Object.entries(videoEasePresets).map(([value, [label]]) =>
            `<option value="${value}" ${mode === value ? 'selected' : ''}>${label}</option>`).join('')}
        </select></label>
        <div data-video-ease-graph>${videoCurveGraphic(curve, (videoFrame - segment.from) / (segment.to - segment.from))}</div>
        <div class="video-ease-handles" ${mode === 'custom' ? '' : 'hidden'}>
          ${videoEaseHandleNames.map((name, index) => `<label>${name.toUpperCase()}
            <input name="${name}" type="number" min="0" max="1" step="any" value="${escape(handles[index])}" required></label>`).join('')}
        </div>
        <div class="video-key-actions"><button type="submit" class="cta" ${!draft || stale || !intended ? 'disabled' : ''}>Apply easing</button>
          <button type="button" data-action="video-ease-discard" ${draft ? '' : 'hidden'}>Discard</button></div>
      </fieldset>
      <p class="muted" data-video-ease-note ${draft && !stale ? '' : 'hidden'}>Draft curve. Playback and exports use saved easing.</p>
      <p class="video-ease-error" role="alert" data-video-ease-error ${intended == null ? '' : 'hidden'}>Enter four values from 0 to 1.</p>
      ${stale ? `<div class="video-ease-conflict" role="status">
        <p>${changedEnd ? 'The destination key changed. Review the new segment before applying.'
          : 'The project changed. Review the saved curve before applying your draft.'}</p>
        <button type="button" data-action="video-ease-review" ${layer.locked || playback ? 'disabled' : ''}>Review latest</button>
      </div>` : ''}
    </form>
  </details>`
}

function videoEaseFormTarget(form) {
  if (mode !== 'video' || playback || busy || drag) return null
  const layer = videoLayer()
  if (!layer || layer.locked || layer.id !== form?.dataset.videoEasing) return null
  const segment = videoEaseSegment(layer, form.dataset.property)
  if (!segment || segment.from !== Number(form.dataset.from) || segment.to !== Number(form.dataset.to)) return null
  return segment
}

function rememberVideoEase(input) {
  if (input.id === 'video-easing-channel') {
    const layer = videoLayer()
    if (layer && !playback && videoProperties.includes(input.value)) {
      videoEaseChannels.set(layer.id, input.value)
      renderVideoKeys()
      $('#video-easing-channel')?.focus({preventScroll: true})
    }
    return true
  }
  const form = input.closest('[data-video-easing]')
  if (!form) return false
  const segment = videoEaseFormTarget(form)
  if (!segment) return true
  const key = videoEaseId(segment.id, segment.property, segment.from)
  let draft = videoEaseDrafts.get(key)
  if (!draft) {
    draft = {...segment, revision: Number(form.dataset.revision), mode: Array.isArray(segment.curve) ? 'custom' : segment.curve,
      handles: (videoCurveControls(segment.curve) ?? videoLinearHandles).map(String)}
    videoEaseDrafts.set(key, draft)
  }
  if (input.name === 'preset') {
    draft.mode = input.value
    if (draft.mode !== 'custom') {
      const controls = videoCurveControls(draft.mode)
      if (controls) draft.handles = controls.map(String)
    }
    renderVideoKeys()
    $('#video-easing-preset')?.focus({preventScroll: true})
  } else if (videoEaseHandleNames.includes(input.name)) {
    draft.handles[videoEaseHandleNames.indexOf(input.name)] = input.value
    const intended = videoEaseDraftCurve(draft)
    const stale = draft.revision !== doc.revision || draft.to !== segment.to
    form.querySelector('[data-video-ease-graph]').innerHTML =
      videoCurveGraphic(stale ? segment.curve : intended ?? segment.curve, (videoFrame - segment.from) / (segment.to - segment.from))
    form.querySelector('[data-video-ease-error]').hidden = intended != null
    form.querySelector('[data-video-ease-note]').hidden = stale
    form.querySelector('[type=submit]').disabled = stale || !intended
    form.querySelector('[data-action="video-ease-discard"]').hidden = false
  }
  draw()
  return true
}

function videoEaseAction(action, control) {
  const form = control.closest('[data-video-easing]')
  const segment = videoEaseFormTarget(form)
  if (!segment) return
  const key = videoEaseId(segment.id, segment.property, segment.from)
  const draft = videoEaseDrafts.get(key)
  if (!draft) return
  if (action === 'video-ease-discard') videoEaseDrafts.delete(key)
  else {
    draft.to = segment.to
    draft.revision = doc.revision
  }
  renderVideoKeys()
  draw()
  const target = action === 'video-ease-discard' ? '#video-easing-preset' : '[data-video-easing] [type=submit]:enabled'
  $(target)?.focus({preventScroll: true})
}

async function applyVideoEase(form) {
  const segment = videoEaseFormTarget(form)
  if (!segment) return
  const key = videoEaseId(segment.id, segment.property, segment.from)
  const draft = videoEaseDrafts.get(key)
  if (!draft) return
  if (!draft) return
  if (draft.revision !== doc.revision || draft.to !== segment.to) { say('Review the latest segment before applying easing'); return }
  const curve = videoEaseDraftCurve(draft)
  if (!curve) return
  form.querySelector('fieldset').disabled = true
  if (await apply([{op: 'set_key', id: segment.id, frame: segment.from, easing: {[segment.property]: curve}}],
    draft.revision) && videoEaseDrafts.get(key) === draft) videoEaseDrafts.delete(key)
  if (mode === 'video') { renderVideoKeys(); draw() }
}

const videoPathDrafts = new Map(), videoPathSelection = new Map()
let videoPathOpen = false, videoPathAdvancedOpen = false

const savedVideoPaths = layer => (layer.keyframes || []).filter(key => key.motion_path)

function videoPathState(layer) {
  const paths = savedVideoPaths(layer)
  const draft = videoPathDrafts.get(layer.id)
  const preferred = draft?.choice ?? videoPathSelection.get(layer.id) ?? paths.find(key =>
    key.frame <= videoFrame && videoFrame <= key.frame + key.motion_path.duration)?.frame ?? paths[0]?.frame ?? 'new'
  const key = paths.find(key => key.frame === preferred), path = key?.motion_path
  const choice = draft ? preferred : key?.frame ?? 'new'
  const frames = doc.timeline.frames
  const gaps = []
  let next = 0
  for (const item of [...paths].sort((a, b) => a.frame - b.frame)) {
    if (item.frame - next >= 2) gaps.push([next, item.frame - 1])
    next = item.frame + item.motion_path.duration + 1
  }
  if (frames - next >= 2) gaps.push([next, frames - 1])
  const available = gaps.find(([start, end]) => videoFrame >= start && videoFrame <= end)
    ?? gaps.find(([start]) => start > videoFrame) ?? gaps.at(-1)
  const from = key?.frame ?? (available ? Math.min(available[1] - 1, Math.max(available[0], videoFrame)) : 0)
  const to = path ? from + path.duration : Math.min(from + 12, available?.[1] ?? frames - 1)
  const values = draft?.values ?? {from, to, d: path?.d ?? '', orient: path?.orient ?? false,
    ease: Array.isArray(path?.ease) ? path.ease.join(', ') : path?.ease ?? 'linear',
    pins: (path?.pins || []).map(pin => `${pin.anchor}: ${from + pin.offset}`).join('\n')}
  return {paths, choice, key, draft, values, available}
}

const videoPathSnapshot = paths => JSON.stringify(paths.map(({frame, motion_path}) => [frame, motion_path]))

function motionPathGeometry(d) {
  if (!d || d.length > 16384 || /[^MLQCZ\dEe+.,\s-]/.test(d)) return ''
  const tokens = d.match(pathTokens) || [], points = [], anchors = [], handles = []
  for (let i = 0; i < tokens.length;) {
    const command = tokens[i++], arity = pathArity[command]
    if (arity === undefined || i + arity * 2 > tokens.length || (!points.length && command !== 'M')) return ''
    if (command === 'M' && points.length || command === 'Z' && i !== tokens.length) return ''
    const segment = [], previous = anchors.at(-1)
    for (let j = 0; j < arity; j++) {
      const index = i, x = Number(tokens[i++]), y = Number(tokens[i++])
      if (!Number.isFinite(x) || !Number.isFinite(y) || Math.abs(x) > 4294967295 || Math.abs(y) > 4294967295) return null
      const point = {x, y, index}
      segment.push(point)
      points.push(point)
    }
    if (arity) {
      const endpoint = segment.at(-1)
      anchors.push(endpoint)
      if (arity > 1) handles.push({...segment[0], anchor: previous})
      if (arity === 3) handles.push({...segment[1], anchor: endpoint})
    }
  }
  return anchors.length < 2 ? null : {tokens, points, anchors, handles, closed: tokens.at(-1) === 'Z'}
}

const videoPathPointSelection = new Map()
let videoPathDrag = null

function motionPathPreview(d, selected, pins, enabled, frame) {
  const geometry = motionPathGeometry(d)
  if (!geometry) return '<span>Choose a preset or enter an absolute path to preview it.</span>'
  const {points, anchors, handles, closed} = geometry
  const xs = points.map(point => point.x), ys = points.map(point => point.y)
  const minX = Math.min(...xs), minY = Math.min(...ys)
  const width = Math.max(...xs) - minX, height = Math.max(...ys) - minY
  const unit = Math.min(244 / Math.max(width, 1e-10), 62 / Math.max(height, 1e-10))
  const x = (280 - width * unit) / 2, y = (94 - height * unit) / 2
  const tx = x - minX * unit, ty = y - minY * unit
  return motionPathDrawing(geometry, {unit, tx, ty}, selected, pins, enabled, frame)
}

function motionPathDrawing({tokens, anchors, handles}, {unit, tx, ty}, selected, pins, enabled, frame) {
  const position = point => [point.x * unit + tx, point.y * unit + ty]
  const pinned = new Set(pins.split('\n').filter(line => line.trim()).map(line => Number(line.split(':')[0])))
  const renderPoint = (point, label, anchor) => {
    const [x, y] = position(point)
    return `<g transform="translate(${x} ${y})" data-path-point="${point.index}"
      class="${point.index === selected ? 'selected' : ''} ${anchor && pinned.has(Number(label)) ? 'pinned' : ''}"
      ${enabled ? `tabindex="0" role="button" aria-label="${anchor ? 'Anchor' : 'Curve handle'} ${label}"` : ''}>
      <circle r="${anchor ? 9 : 6}"/>${anchor ? `<text y="3" text-anchor="middle">${label}</text>` : ''}</g>`
  }
  return `<svg viewBox="0 0 280 94" aria-label="Motion path preview" data-unit="${unit}" data-tx="${tx}" data-ty="${ty}">
    <path d="${escape(tokens.join(' '))}" transform="matrix(${unit} 0 0 ${unit} ${tx} ${ty})" vector-effect="non-scaling-stroke"/>
    ${handles.map(handle => {
      const [x, y] = position(handle), [ax, ay] = position(handle.anchor)
      return `<line x1="${x}" y1="${y}" x2="${ax}" y2="${ay}" vector-effect="non-scaling-stroke"/>`
    }).join('')}
    ${handles.map((point, index) => renderPoint(point, index + 1, false)).join('')}
    ${anchors.map((point, index) => renderPoint(point, index, true)).join('')}
    ${frame ? `<circle class="video-path-frame-point" cx="${position({x: frame[0], y: frame[1]})[0]}" cy="${position({x: frame[0], y: frame[1]})[1]}" r="3"/>` : ''}
  </svg>`
}

function videoPathPointFields(layer, state) {
  const geometry = motionPathGeometry(state.values.d)
  if (!geometry) return ''
  const selected = videoPathPointSelection.get(layer.id)
  const point = geometry.points.find(point => point.index === selected) ?? geometry.anchors[0]
  const anchor = geometry.anchors.indexOf(point)
  const pin = state.values.pins.split('\n').find(line => Number(line.split(':')[0]) === anchor)?.split(':')[1]?.trim()
  const canPin = anchor > 0 && (geometry.closed || anchor < geometry.anchors.length - 1)
  return `<div class="video-path-point-fields">
    <label class="field">Point<select id="video-path-point" name="point">
      ${geometry.anchors.map(({index}, i) => `<option value="${index}" ${index === point.index ? 'selected' : ''}>Anchor ${i}</option>`).join('')}
      ${geometry.handles.map(({index}, i) => `<option value="${index}" ${index === point.index ? 'selected' : ''}>Handle ${i + 1}</option>`).join('')}
    </select></label>
    <div class="pair">
      ${['x','y'].map(axis => `<label class="field">${axis.toUpperCase()}<input id="video-path-point-${axis}" name="point-${axis}" type="number" step="any" value="${point[axis]}"></label>`).join('')}
    </div>
    ${canPin ? `<div class="video-path-pin">
      <label class="field">Pinned frame<input id="video-path-pin-frame" name="pin-frame" type="number" step="1" min="${Number(state.values.from) + 1}" max="${Number(state.values.to) - 1}" value="${pin ?? ''}"></label>
      <button type="button" id="video-path-pin" data-action="video-path-pin">Set pin</button>
      ${pin === undefined ? '' : '<button type="button" data-action="video-path-unpin">Remove pin</button>'}
    </div>` : ''}
  </div>`
}

function videoPathInspector(layer) {
  const state = videoPathState(layer)
  const {choice, key, draft, values, paths, available} = state
  const stale = draft && draft.revision !== doc.revision
  const changed = stale && draft.snapshot !== videoPathSnapshot(paths)
  const frames = doc.timeline.frames
  return `<details class="video-path-panel" ${videoPathOpen ? 'open' : ''}>
    <summary>Motion path ${paths.length ? `<span>${paths.length} saved</span>` : ''}</summary>
    <form data-video-path="${escape(layer.id)}" data-revision="${draft?.revision ?? doc.revision}">
      <p class="muted">Move the layer’s pivot along a path. X and Y keys still apply outside the span.</p>
      <fieldset ${layer.locked || playback ? 'disabled' : ''}>
        <label class="field">Span<select id="video-path-span" name="choice" ${draft ? 'disabled' : ''}>
          <option value="new" ${choice === 'new' ? 'selected' : ''}>New motion path</option>
          ${paths.map(({frame, motion_path: path}) => `<option value="${frame}" ${choice === frame ? 'selected' : ''}>Frames ${frame}–${frame + path.duration}</option>`).join('')}
        </select></label>
        <div class="pair">
          <label class="field">Start frame<input id="video-path-from" name="from" type="number" min="0" max="${frames - 1}" step="1" required value="${escape(values.from)}" ${key ? 'readonly' : ''}></label>
          <label class="field">End frame <span class="muted">(inclusive)</span><input id="video-path-to" name="to" type="number" min="0" max="${frames - 1}" step="1" required value="${escape(values.to)}"></label>
        </div>
        <div class="video-path-preview" id="video-path-preview">${motionPathPreview(values.d, videoPathPointSelection.get(layer.id), values.pins, !layer.locked && !playback,
          !draft && key && layer.motion_paths?.find(path => path.from === key.frame)?.samples?.[videoFrame - key.frame])}</div>
        <div class="video-path-buttons">
          <button type="button" id="video-path-line" data-action="video-path-line">Line preset</button>
          <button type="button" id="video-path-arc" data-action="video-path-arc">Arc preset</button>
        </div>
        ${videoPathPointFields(layer, state)}
        <details class="video-path-advanced" ${videoPathAdvancedOpen ? 'open' : ''}><summary>Path data and pin list</summary>
        <label class="field">Path (absolute SVG)
          <textarea id="video-path-d" name="d" maxlength="16384" rows="2" required>${escape(values.d)}</textarea></label>
        <label class="field">Anchor timing <span class="muted">(optional)</span>
          <textarea id="video-path-pins" name="pins" rows="2" placeholder="1: 12">${escape(values.pins)}</textarea></label>
        <p class="muted">Enter one interior anchor per line. <code>1: 12</code> reaches anchor 1 on frame 12.</p>
        </details>
        <label class="video-path-orient"><input id="video-path-orient" name="orient" type="checkbox" ${values.orient ? 'checked' : ''}> Turn with the path</label>
        <label class="field">Easing<select id="video-path-preset" name="preset">
          ${Object.entries(videoEasePresets).map(([value, [label]]) =>
            `<option value="${value}" ${value === (Object.hasOwn(videoEasePresets, values.ease) ? values.ease : 'custom') ? 'selected' : ''}>${label}</option>`).join('')}
        </select></label>
        ${Object.hasOwn(videoEasePresets, values.ease) && values.ease !== 'custom' ? '' : `
          <label class="field">Cubic Bézier <span class="muted">(x1, y1, x2, y2)</span>
            <input id="video-path-ease" name="ease" value="${escape(values.ease === 'custom' ? '0.33, 0, 0.67, 1' : values.ease)}"></label>`}
        ${!key && !available ? '<p class="muted">No free interval of at least two frames. Extend the timeline or clear a saved span.</p>' : ''}
        ${changed ? '<p role="status">Saved paths changed. Discard this draft before editing the latest path.</p>' :
          stale ? '<p role="status">The project changed. Review the draft before saving.</p>' : ''}
        <p class="muted" id="video-path-error" role="status"></p>
        <div class="video-path-buttons">
          <button type="submit" id="video-path-save" class="cta" ${stale || (!key && !available) ? 'disabled' : ''}>Save path</button>
          ${key && !draft ? '<button type="button" id="video-path-clear" data-action="video-path-clear">Clear path</button>' : ''}
          ${stale && !changed ? '<button type="button" id="video-path-review" data-action="video-path-review">Review latest</button>' : ''}
          <button type="button" id="video-path-discard" data-action="video-path-discard" ${draft ? '' : 'hidden'}>Discard draft</button>
        </div>
      </fieldset>
    </form>
  </details>`
}

function videoPathFormLayer(form) {
  const layer = mode === 'video' && doc.timeline && videoLayer()
  return layer && !layer.locked && !busy && !drag && !playback && form?.dataset.videoPath === layer.id ? layer : null
}

function writeVideoPathDraft(form, layer) {
  const state = videoPathState(layer)
  if (!state.draft) videoPathDrafts.set(layer.id, {id: layer.id, revision: Number(form.dataset.revision),
    choice: state.choice, snapshot: videoPathSnapshot(state.paths), values: {...state.values}})
  const draft = videoPathDrafts.get(layer.id)
  for (const name of ['from', 'to', 'd', 'pins']) draft.values[name] = form.elements[name].value
  draft.values.orient = form.elements.orient.checked
  draft.values.ease = form.elements.preset.value === 'custom' ? form.elements.ease?.value ?? 'custom' : form.elements.preset.value
  form.elements.choice.disabled = true
  $('#video-path-clear')?.remove()
  $('#video-path-discard').hidden = false
  $('#video-path-error').textContent = ''
  return draft
}

function rememberVideoPath(input) {
  const form = input.closest('[data-video-path]')
  if (!form) return false
  const layer = videoPathFormLayer(form)
  if (!layer) return true
  if (input.name === 'point') {
    videoPathPointSelection.set(layer.id, Number(input.value))
    renderVideoKeys()
  } else if (input.name === 'pin-frame') {
    return true
  } else if (input.name === 'point-x' || input.name === 'point-y') {
    const point = Number(form.elements.point.value)
    const axis = input.name.at(-1), value = input.valueAsNumber
    if (Number.isFinite(value) && Math.abs(value) <= 4294967295) {
      const geometry = motionPathGeometry(form.elements.d.value)
      geometry.tokens[point + (axis === 'x' ? 0 : 1)] = String(value)
      form.elements.d.value = geometry.tokens.join(' ')
      const draft = writeVideoPathDraft(form, layer)
      $('#video-path-preview').innerHTML = motionPathPreview(draft.values.d, point, draft.values.pins, true)
    }
  } else if (input.name === 'choice') {
    videoPathSelection.set(layer.id, input.value === 'new' ? 'new' : Number(input.value))
    if (input.value === 'new') renderVideoKeys()
    else seekVideo(Number(input.value))
  } else {
    const draft = writeVideoPathDraft(form, layer)
    if (input.name === 'd') {
      $('#video-path-preview').innerHTML = motionPathPreview(draft.values.d, videoPathPointSelection.get(layer.id), draft.values.pins, true)
      const fields = form.querySelector('.video-path-point-fields')
      if (fields) fields.outerHTML = videoPathPointFields(layer, videoPathState(layer))
      else form.querySelector('.video-path-advanced').insertAdjacentHTML('beforebegin', videoPathPointFields(layer, videoPathState(layer)))
    }
    if (input.name === 'from' || input.name === 'to') {
      const frame = form.elements['pin-frame']
      if (frame) { frame.min = Number(draft.values.from) + 1; frame.max = Number(draft.values.to) - 1 }
    }
    if (input.name === 'preset') renderVideoKeys()
  }
  return true
}

function parseVideoPathEase(value) {
  if (Object.hasOwn(videoEasePresets, value) && value !== 'custom') return value
  const parts = value.split(',').map(part => part.trim())
  const values = parts.map(Number)
  if (parts.length !== 4 || parts.some(part => !part) || values.some(n => !(n >= 0 && n <= 1)))
    throw Error('Enter four easing coordinates from 0 to 1.')
  return values
}

async function commitVideoPath(form, layer, change) {
  const revision = Number(form.dataset.revision)
  if (revision !== doc.revision) { $('#video-path-error').textContent = 'Review the latest revision before saving.'; return }
  let error = ''
  const saved = await apply([change], revision, message => { error = message })
  if (saved) {
    videoPathDrafts.delete(layer.id)
    videoPathSelection.set(layer.id, change.op === 'clear_motion_path' ? 'new' : change.from)
  }
  if (mode !== 'video' || videoLayer()?.id !== layer.id) return
  renderVideoKeys()
  if (error) $('#video-path-error').textContent = error
  if (saved) $('#video-path-span')?.focus({preventScroll: true})
}

function saveVideoPath(form) {
  const layer = videoPathFormLayer(form)
  if (!layer || Number(form.dataset.revision) !== doc.revision) return
  const {key, paths} = videoPathState(layer), draft = writeVideoPathDraft(form, layer)
  const {d, orient, ease} = draft.values
  const from = form.elements.from.valueAsNumber, to = form.elements.to.valueAsNumber
  try {
    if (!(from < to)) throw Error('End frame must follow start frame.')
    if (paths.some(item => item !== key && from <= item.frame + item.motion_path.duration && to >= item.frame))
      throw Error('Choose a span that does not overlap another motion path.')
    const pins = draft.values.pins.split('\n').map(line => line.trim()).filter(Boolean).map(line => {
      const match = line.match(/^(\d+)\s*:\s*(\d+)$/)
      if (!match) throw Error('Enter each anchor as anchor: frame.')
      const pin = {anchor: Number(match[1]), frame: Number(match[2])}
      return pin
    })
    if (pins.some((pin, i) => pin.anchor < 1 || pin.frame <= from || pin.frame >= to ||
      i && (pin.anchor <= pins[i - 1].anchor || pin.frame <= pins[i - 1].frame))) {
      throw Error('Pins must be interior and in ascending anchor and frame order.')
    }
    commitVideoPath(form, layer, {op: 'set_motion_path', id: layer.id, from, to, d, orient, ease: parseVideoPathEase(ease), pins})
  } catch (error) {
    $('#video-path-error').textContent = error.message
  }
}

function videoPathAction(action, control) {
  const form = control.closest('[data-video-path]'), layer = videoPathFormLayer(form)
  if (!layer) return
  const {key, paths, draft} = videoPathState(layer)
  if (action === 'video-path-clear' && key && !draft) {
    commitVideoPath(form, layer, {op: 'clear_motion_path', id: layer.id, from: key.frame})
    return
  }
  if (action === 'video-path-pin' || action === 'video-path-unpin') {
    const pin = form.elements['pin-frame']
    if (!pin) return
    const geometry = motionPathGeometry(form.elements.d.value)
    const anchor = geometry.anchors.findIndex(point => point.index === Number(form.elements.point.value))
    if (action === 'video-path-pin' && (!pin.value || !pin.reportValidity())) return
    const lines = form.elements.pins.value.split('\n').filter(line => line.trim() && Number(line.split(':')[0]) !== anchor)
    if (action === 'video-path-pin') lines.push(`${anchor}: ${pin.value}`)
    form.elements.pins.value = lines.sort((a,b) => Number(a.split(':')[0]) - Number(b.split(':')[0])).join('\n')
    writeVideoPathDraft(form, layer)
  }
  if (action === 'video-path-discard') videoPathDrafts.delete(layer.id)
  if (action === 'video-path-review' && draft?.snapshot === videoPathSnapshot(paths)) draft.revision = doc.revision
  if (action === 'video-path-line' || action === 'video-path-arc') {
    const pose = sampleVideoLayer(layer, null, false, false)
    const x = roundCoordinate(pose.x + videoChannelValue(pose, 'anchor_x'))
    const y = roundCoordinate(pose.y + videoChannelValue(pose, 'anchor_y'))
    const width = Math.max(24, Math.min(200, Math.round(activeBoard().width / 4)))
    form.elements.d.value = action === 'video-path-line' ? `M ${x} ${y} L ${x + width / 2} ${y} L ${x + width} ${y}` :
      `M ${x} ${y} Q ${x + width / 4} ${y - width / 4} ${x + width / 2} ${y - width / 4} Q ${x + 3 * width / 4} ${y - width / 4} ${x + width} ${y}`
    writeVideoPathDraft(form, layer)
  }
  renderVideoKeys()
  if (action === 'video-path-discard') $('#video-path-span')?.focus({preventScroll: true})
}

function finishVideoPathDrag(save) {
  const gesture = videoPathDrag
  if (!gesture) return
  videoPathDrag = null
  const {preview, form, layer, pointer, moved, d, revision, index} = gesture
  if (preview.hasPointerCapture(pointer)) preview.releasePointerCapture(pointer)
  if (!preview.isConnected || videoPathFormLayer(form)?.id !== layer.id) return
  if (save && moved && revision === doc.revision) {
    form.elements.d.value = d
    writeVideoPathDraft(form, layer)
  }
  videoPathPointSelection.set(layer.id, index)
  renderVideoKeys()
  document.querySelector(`#video-path-preview [data-path-point="${index}"]`)?.focus({preventScroll: true})
}

document.addEventListener('pointerdown', event => {
  const point = event.target.closest('#video-path-preview [data-path-point]')
  const form = point?.closest('[data-video-path]'), layer = videoPathFormLayer(form)
  if (!layer || event.button !== 0 || videoPathDrag || !event.isPrimary) return
  const preview = point.closest('#video-path-preview'), svg = preview.querySelector('svg')
  const matrix = svg.getScreenCTM()
  if (!matrix) return
  const {unit, tx, ty} = Object.fromEntries(Object.entries(svg.dataset).map(([key, value]) => [key, Number(value)]))
  const index = Number(point.dataset.pathPoint)
  const geometry = motionPathGeometry(form.elements.d.value)
  videoPathDrag = {preview, form, layer, index, geometry, unit, tx, ty, inverse: matrix.inverse(),
    revision: Number(form.dataset.revision), pointer: event.pointerId, x: event.clientX, y: event.clientY}
  preview.setPointerCapture(event.pointerId)
  event.preventDefault()
})

document.addEventListener('pointermove', event => {
  const gesture = videoPathDrag
  if (!gesture || event.pointerId !== gesture.pointer) return
  if (!gesture.preview.isConnected || doc.revision !== gesture.revision) {
    finishVideoPathDrag(false)
    return
  }
  if (!gesture.moved && Math.hypot(event.clientX - gesture.x, event.clientY - gesture.y) < 3) return
  const {unit, tx, ty, geometry, index} = gesture
  const point = new DOMPoint(event.clientX, event.clientY).matrixTransform(gesture.inverse)
  const limit = value => Math.max(-4294967295, Math.min(4294967295, roundCoordinate(value)))
  geometry.tokens[index] = String(limit((point.x - tx) / unit))
  geometry.tokens[index + 1] = String(limit((point.y - ty) / unit))
  gesture.moved = true
  gesture.d = geometry.tokens.join(' ')
  const updated = motionPathGeometry(gesture.d)
  if (updated) gesture.preview.innerHTML = motionPathDrawing(updated, gesture, index, gesture.form.elements.pins.value, true)
})

document.addEventListener('pointerup', event => {
  if (videoPathDrag?.pointer === event.pointerId) finishVideoPathDrag(true)
})
document.addEventListener('pointercancel', event => {
  if (videoPathDrag?.pointer === event.pointerId) finishVideoPathDrag(false)
})
document.addEventListener('lostpointercapture', event => {
  if (videoPathDrag?.pointer === event.pointerId) finishVideoPathDrag(false)
})
document.addEventListener('keydown', event => {
  if (event.key === 'Escape' && videoPathDrag) {
    event.preventDefault()
    event.stopImmediatePropagation()
    finishVideoPathDrag(false)
    return
  }
  const point = event.target.closest?.('#video-path-preview [data-path-point]')
  if (!point || !['Enter', ' '].includes(event.key)) return
  const layer = videoPathFormLayer(point.closest('[data-video-path]'))
  if (!layer) return
  event.preventDefault()
  videoPathPointSelection.set(layer.id, Number(point.dataset.pathPoint))
  renderVideoKeys()
  $('#video-path-point-x')?.focus()
}, true)

function videoKeyInspector() {
  const layer = videoLayer()
  if (!doc.timeline || !layer) {
    return `<section class="block video-keys"><h3>Keyframes</h3><p class="muted">${doc.timeline
      ? 'Select a layer to animate its position, opacity, or transform.' : 'Create a timeline to add keyframes.'}</p></section>`
  }
  const sample = sampleVideoLayer(layer, null, !playback, false, false)
  const keyframe = layer.keyframes?.find(item => item.frame === videoFrame)
  const draft = currentVideoKeyDraft()
  const revision = draft?.revision ?? doc.revision, stale = revision !== doc.revision
  const keyed = property => draft?.fields[property]?.checked ?? (keyframe?.[property] !== undefined)
  const channel = property => `<div class="video-channel">
    <label class="field">${videoPropertyLabels[property]}<input type="number" name="${property}" step="any"
      ${property === 'opacity' ? 'min="0" max="100"' : ''} value="${escape(draft?.fields[property]?.value
        ?? videoFieldValue(videoChannelValue(sample, property), property))}" required></label>
    <input type="checkbox" name="key-${property}" aria-label="Key ${videoPropertyLabels[property]} at this frame" ${keyed(property) ? 'checked' : ''}>
  </div>`
  return `<section class="block video-keys" aria-label="Layer keyframes">
    <h3>${escape(title(layer))}</h3>
    <p class="muted">Frame ${videoFrame} · ${keyframe ? 'Keyframe' : 'No key on this frame'}</p>
    ${layer.locked ? '<p class="muted">Unlock this layer in Draw or Photo to edit keys.</p>' : ''}
    ${videoShapeInspector(layer, keyframe)}
    ${videoHintsInspector(layer)}
    ${videoPathInspector(layer)}
    <form data-video-key="${layer.id}" data-frame="${videoFrame}" data-revision="${revision}" novalidate>
      <fieldset ${playback || layer.locked ? 'disabled' : ''}>
        ${videoProperties.slice(0, 3).map(channel).join('')}
        <details class="video-motion" ${videoMotionOpen ? 'open' : ''}>
          <summary>Transform${videoMotionProperties.some(keyed) ? '<span>Keyed</span>' : ''}</summary>
          ${videoMotionProperties.slice(0, 3).map(channel).join('')}
          <div class="video-keep-area">
            <button type="button" id="video-keep-area" data-action="video-keep-area" data-layer-id="${escape(layer.id)}"
              data-revision="${doc.revision}" aria-describedby="video-keep-area-description" aria-pressed="${Boolean(layer.keep_area)}">
              <span class="video-keep-area-switch" aria-hidden="true"></span> Keep area
            </button>
            <p id="video-keep-area-description" class="muted">Animate one scale axis to have the other compensate.</p>
            <p id="video-keep-area-preview" class="muted">${videoAreaPreviewText(layer)}</p>
          </div>
          ${videoMotionProperties.slice(3).map(channel).join('')}
          <p class="muted">Anchor offsets start at the layer origin. The default pivot is its center.</p>
        </details>
        <div class="video-key-actions">
          <button type="submit" class="cta" ${stale || !videoScalarProperties.some(keyed) ? 'disabled' : ''}>Set keyframe</button>
          <button type="button" data-action="video-discard-key" ${draft ? '' : 'hidden'}>Discard draft</button>
        </div>
        <p class="muted" data-video-draft ${draft && !stale ? '' : 'hidden'}>Draft preview. Playback and exports use saved keys.</p>
        ${keyframe ? `<div class="video-remove">
          <label>Remove <select name="remove"><option value="">All channels</option>
            ${videoProperties.filter(property => keyframe[property] !== undefined)
              .map(property => `<option value="${property}">${videoPropertyLabels[property]}</option>`).join('')}</select></label>
          <button type="button" data-action="video-remove" ${stale ? 'disabled' : ''}>Remove key</button>
        </div>` : ''}
      </fieldset>
    </form>
    ${stale ? '<p class="muted" role="status">The project changed. Review your draft with the latest untouched channels.</p><button type="button" data-action="video-review-key">Review latest</button>' : ''}
    ${videoEasingInspector(layer)}
  </section>`
}

function rememberVideoEdit(input) {
  const settings = input.closest('[data-video-settings]')
  if (settings) {
    const fps = settings.elements.fps
    videoSettingsDraft = {revision: Number(settings.dataset.revision),
      fps: fps.disabled ? videoSettingsDraft?.fps ?? String(doc.timeline.fps) : fps.value,
      frames: settings.elements.frames.value}
    $('#video-settings-discard').hidden = false
    return true
  }
  const form = input.closest('[data-video-key]')
  if (!form || input.name === 'remove') return false
  const isCheckbox = input.name.startsWith('key-')
  const key = isCheckbox ? input.name.slice(4) : input.name
  if (!videoScalarProperties.includes(key) || busy || playback) return true
  const id = form.dataset.videoKey, frame = Number(form.dataset.frame)
  const keyId = videoKeyId(id, frame), checkbox = form.elements['key-' + key]
  if (!isCheckbox) checkbox.checked = true
  const draft = videoKeyDrafts.get(keyId) ?? {id, frame, revision: Number(form.dataset.revision), fields: {}}
  const entry = draft.fields[key] ?? {}
  entry.checked = checkbox.checked
  if (!isCheckbox) entry.value = input.value
  draft.fields[key] = entry
  videoKeyDrafts.set(keyId, draft)
  const stale = draft.revision !== doc.revision
  form.querySelector('[type=submit]').disabled = stale || !videoScalarProperties.some(key => form.elements['key-' + key].checked)
  form.querySelector('[data-video-draft]').hidden = stale
  form.querySelector('[data-action="video-discard-key"]').hidden = false
  const areaPreview = $('#video-keep-area-preview')
  if (areaPreview) areaPreview.textContent = videoAreaPreviewText(videoLayer())
  draw()
  return true
}

async function applyVideoSettings(form) {
  if (mode !== 'video' || busy || drag) return
  const revision = Number(form.dataset.revision)
  if (revision !== doc.revision) { say('Review the latest timeline before applying'); return }
  stopVideo()
  const pending = videoSettingsDraft
  videoSettingsDraft = null
  const linked = audioClips().some(clip => clip.linked_layer)
  const fps = linked ? doc.timeline.fps : form.elements.fps.valueAsNumber
  const frames = form.elements.frames.valueAsNumber
  if (!await apply([{op: 'set_timeline', fps, frames}], revision)) {
    videoSettingsDraft ||= pending || {revision, fps, frames}
    panels()
  } else if (linked && pending && Number(pending.fps) !== fps) {
    videoSettingsDraft = {revision: doc.revision, fps: pending.fps, frames}
    panels()
  }
}

async function applyVideoKey(form) {
  const layer = videoLayer()
  const revision = Number(form.dataset.revision)
  if (mode !== 'video' || playback || busy || drag || !layer || layer.locked
    || layer.id !== form.dataset.videoKey || Number(form.dataset.frame) !== videoFrame) return
  if (revision !== doc.revision) { say('Review the latest frame before applying'); return }
  const change = {op: 'set_key', id: layer.id, frame: videoFrame}
  const pending = currentVideoKeyDraft()
  for (const key of videoScalarProperties) {
    if (!form.elements['key-' + key].checked || pending && !Object.hasOwn(pending.fields, key)) continue
    const input = form.elements[key]
    const value = videoValueFromField(input.value, key)
    if (value == null || !input.checkValidity()) { input.reportValidity(); return }
    change[key] = value
  }
  if (Object.keys(change).length === 3) {
    if (pending) {
      videoKeyDrafts.delete(videoKeyId(layer.id, videoFrame))
      renderVideoKeys()
      draw()
    }
    return
  }
  const id = videoKeyId(layer.id, videoFrame)
  videoKeyDrafts.delete(id)
  form.querySelector('fieldset').disabled = true
  if (!await apply([change], revision) && pending && !videoKeyDrafts.has(id)) videoKeyDrafts.set(id, pending)
  if (mode === 'video') { renderVideoKeys(); draw() }
}

async function removeVideoKey() {
  const form = $('[data-video-key]'), layer = videoLayer()
  if (!form || !layer || layer.locked || playback || busy || drag) return
  const revision = Number(form.dataset.revision)
  if (revision !== doc.revision) { say('Review the latest frame before removing a key'); return }
  const property = form.elements.remove.value, frame = videoFrame
  const id = videoKeyId(layer.id, frame), pending = currentVideoKeyDraft()
  form.querySelector('fieldset').disabled = true
  if (await apply([{op: 'remove_key', id: layer.id, frame, ...(property ? {property} : {})}], revision) && pending) {
    if (property) delete pending.fields[property]
    if (!property || !Object.keys(pending.fields).length) videoKeyDrafts.delete(id)
    else pending.revision = revision + 1
  }
  if (mode === 'video') { renderVideoKeys(); draw() }
}

const AUDIO_MAX_FRAME = 8_388_597
const AUDIO_FILE_MAX_BYTES = 16 * 1024 * 1024
const wavDepthLabels = {'16': '16-bit PCM', '24': '24-bit PCM', '32f': '32-bit float'}
const wavSampleBytes = {'16': 2, '24': 3, '32f': 4}
const wavMaxFrames = depth => Math.floor((32 * 1024 * 1024 - (depth === '32f' ? 56 : 44)) / (2 * wavSampleBytes[depth]))
const audioBounceMaxFrames = (format, depth) => format === 'wav' ? wavMaxFrames(depth)
  : Math.floor((32 * 1024 * 1024 - (depth === '32f' ? 84 : 54)) / (2 * wavSampleBytes[depth]))
function wavDepthField(id, selected = '16') {
  return `<label class="wav-depth" for="${id}">Bit depth<select id="${id}">${Object.entries(wavDepthLabels)
    .map(([depth, label]) => `<option value="${depth}" ${depth===selected?'selected':''}>${label}</option>`).join('')}</select></label>`
}
let audioClipId, audioHead = 0, audioZoom = 1, audioPlacement
let audioContext, audioPlayer, audioStarting, audioMix, audioDownload
const audioDrafts = new Map(), waveformCache = new Map()
let waveformQueue = Promise.resolve()
const audioClips = () => doc?.audio?.clips || []
const audioRate = () => doc?.audio?.sample_rate || 48_000
const audioLength = () => audioClips().reduce((end, clip) => Math.max(end, clip.start + clip.length), sequenceLength())
const currentAudioClip = () => audioClips().find(clip => clip.id === audioClipId) || audioClips()[0]
const audioName = clip => clip.id
const audioTime = frame => {
  const ms = Math.round(frame * 1000 / audioRate())
  return `${Math.floor(ms / 60_000)}:${(ms % 60_000 / 1000).toFixed(3).padStart(6, '0')}`
}

const BEATS_BAR = 384, BEATS_STEP = 24
const beatVoices = {kick:'Kick', snare:'Snare', hat:'Hat', bass:'Bass', keys:'Keys'}
const beatPitchNames = ['C','C♯','D','D♯','E','F','F♯','G','G♯','A','A♯','B']
let audioView = 'clips', beatPatternId, beatNoteId, beatPlacementId
let beatBar = 0, beatVoice = 'keys', beatOctave = 4, beatFocus = {}, beatMessage = ''
const beatDrafts = new Map()
window.addEventListener('beforeunload', event => {
  if (!beatDrafts.size) return
  event.preventDefault()
  event.returnValue = ''
})
const sequenceState = () => doc?.audio?.sequence ?? {bpm:120, swing:0, patterns:[], placements:[]}
const activeBeatPattern = () => sequenceState().patterns.find(item => item.id === beatPatternId) || sequenceState().patterns[0]
const beatTicks = frames => frames * sequenceState().bpm * 96 / (audioRate() * 60)
const beatSamples = ticks => Math.round(ticks * audioRate() * 60 / (sequenceState().bpm * 96))
const beatPitch = key => beatPitchNames[key % 12] + (Math.floor(key / 12) - 1)
const beatPosition = tick => `${Math.floor(tick / BEATS_BAR) + 1}.${Math.floor(tick % BEATS_BAR / 96) + 1}`
const activeBeatNote = () => activeBeatPattern()?.notes.find(note => note.id === beatNoteId)

function sequenceLength() {
  const {patterns, placements} = sequenceState()
  if (!placements.length) return beatSamples((patterns[0]?.bars ?? 0) * BEATS_BAR)
  const bars = new Map(patterns.map(pattern => [pattern.id, pattern.bars]))
  return beatSamples(placements.reduce((end, placement) => Math.max(end,
    placement.start + (bars.get(placement.pattern) ?? 0) * BEATS_BAR), 0))
}

function restoreAudioView() {
  audioView = new URLSearchParams(location.hash.slice(1)).get('view') === 'beats' ? 'beats' : 'clips'
}

function setAudioView(view) {
  if (mode !== 'audio' || view === audioView) return
  audioView = view
  updateRoute('pushState')
  panels()
}

const beatDraftKey = (kind, id) => JSON.stringify([kind, id])
const beatDraft = (kind, id = '') => beatDrafts.get(beatDraftKey(kind, id))

function beatInput(name, label, value, min, max, step = 1) {
  return `<label>${label}<input name="${name}" type="number" value="${escape(value)}" min="${min}" max="${max}" step="${step}" required></label>`
}

function beatControls(kind, id, title, fields, controls = '', submit = 'Apply') {
  const draft = beatDraft(kind, id), stale = draft && draft.revision !== doc.revision
  const unavailable = draft && beatMissingDraft(draft)
  return `<form id="beats-${kind}-form" class="beat-form" data-beat-form="${kind}" data-beat-id="${escape(id)}" data-revision="${draft?.revision ?? doc.revision}">
    ${title ? `<h3>${title}</h3>` : ''}
    <div class="beat-fields">${fields}</div>
    <div class="beat-form-actions"><button type="submit" class="cta" ${stale || unavailable ? 'disabled' : ''}>${submit}</button>
      ${controls}
      <button type="button" data-beats="discard" ${draft ? '' : 'hidden'}>Discard</button>
      ${stale && !unavailable ? '<button type="button" data-beats="review">Review latest</button>' : ''}
    </div>
    ${stale ? '<p class="beat-status">The project changed. Review the latest revision before applying this draft.</p>' : ''}
  </form>`
}

function beatGrid(pattern, piano) {
  const base = beatBar * BEATS_BAR, begin = piano ? (beatOctave + 1) * 12 : 0
  const rows = piano ? Array.from({length:Math.min(12, 128 - begin)}, (_, i) => [beatVoice, begin + Math.min(11, 127 - begin) - i])
    : Object.keys(beatVoices).slice(0, 3).map(voice => [voice, 60])
  const noteCells = new Map()
  for (const note of pattern.notes) {
    if ((piano ? note.voice !== beatVoice || note.key < begin || note.key >= begin + 12 : !['kick','snare','hat'].includes(note.voice))
      || note.start + note.length <= base || note.start >= base + BEATS_BAR) continue
    const row = piano ? note.voice + note.key : note.voice
    const first = Math.max(0, Math.floor((note.start - base) / BEATS_STEP))
    const end = piano ? Math.min(15, Math.floor((note.start + note.length - 1 - base) / BEATS_STEP)) : first
    for (let index = first; index <= end; index++) {
      const key = row + ':' + index, old = noteCells.get(key)
      if (!old || note.id === beatNoteId || note.start >= base + index * BEATS_STEP && note.start < base + (index + 1) * BEATS_STEP)
        noteCells.set(key, note)
    }
  }
  const grid = piano ? 'piano' : 'steps'
  return `<div class="beat-grid-scroll"><div class="beat-grid" id="beats-${grid}" role="group" aria-label="${piano ? 'Piano roll' : 'Drum step sequencer'}">
    <div class="beat-grid-row beat-ruler" aria-hidden="true"><span>${piano ? 'Pitch' : 'Step'}</span>${Array.from({length:16},(_,i)=>`<span>${i+1}</span>`).join('')}</div>
    ${rows.map(([voice,key], row) => {
      const label = piano ? beatPitch(key) : beatVoices[voice]
      return `<div class="beat-grid-row ${piano && [1,3,6,8,10].includes(key % 12) ? 'beat-black-key' : ''}"><span>${label}</span>
        ${Array.from({length:16},(_,step) => {
          const id = `beats-${grid}-${row}-${step}`, note = noteCells.get((piano ? voice + key : voice) + ':' + step)
          const active = note?.id === beatNoteId && Boolean(note)
          const tab = beatFocus[grid] === id || !beatFocus[grid] && row === 0 && step === 0
          return `<button type="button" id="${id}" class="beat-cell ${note ? 'has-note' : ''} ${active ? 'selected-note' : ''}"
            data-beats="cell" data-grid="${grid}" data-row="${row}" data-step="${step}" data-voice="${voice}" data-key="${key}"
            data-note="${escape(note?.id ?? '')}" aria-label="${label}, step ${step+1}${note ? ', note' : ', empty'}"
            aria-pressed="${Boolean(note)}" tabindex="${tab ? 0 : -1}" ${note ? `style="--velocity:${.4 + note.velocity * .6}"` : ''}></button>`
        }).join('')}</div>`
    }).join('')}
  </div></div>`
}

function beatNoteInspector(pattern) {
  const note = activeBeatNote(), start = beatBar * BEATS_BAR, end = start + BEATS_BAR
  const notes = pattern.notes.filter(item => item.start < end && item.start + item.length > start)
    .sort((a,b) => a.start-b.start || a.key-b.key)
  if (note && !notes.includes(note)) notes.unshift(note)
  const picker = notes.length ? `<label class="beat-note-picker">Note<select id="beats-note-select">
    <option value="">Select a note</option>${notes.map(item => `<option value="${escape(item.id)}" ${item.id===note?.id?'selected':''}>
      ${beatVoices[item.voice]}${['keys','bass'].includes(item.voice)?' '+beatPitch(item.key):''} · tick ${item.start} · ${escape(item.id)}</option>`).join('')}</select></label>` : ''
  if (!note) return picker + '<p class="beat-hint">Click a step to add a note. Select a note to change its timing, pitch or velocity.</p>'
  const id = beatDraftKey(pattern.id, note.id), values = {...note, velocity:note.velocity * 100, ...beatDraft('note', id)?.values}
  return picker + beatControls('note', id, `${beatVoices[note.voice]} note`,
    `<label>Voice<select name="voice">${Object.entries(beatVoices).map(([key,label])=>`<option value="${key}" ${key===values.voice?'selected':''}>${label}</option>`).join('')}</select></label>` +
    beatInput('start','Start tick',values.start,0,pattern.bars*BEATS_BAR-1) +
    beatInput('length','Length (ticks)',values.length,1,pattern.bars*BEATS_BAR) +
    beatInput('key','MIDI key',values.key,0,127) +
    beatInput('velocity','Velocity %',values.velocity,0,100,'any') +
    beatInput('pan','Pan',values.pan,-1,1,'any'),
    '<button type="button" data-beats="note-remove">Remove note</button>')
}

function beatPatternOptions(patterns, selected) {
  return patterns.map(item => `<option value="${escape(item.id)}" ${item.id === selected ? 'selected' : ''}>${escape(item.name)}</option>`).join('')
}

function beatPlaylist(pattern, sequence) {
  const {patterns, placements} = sequence
  const ordered = [...placements].sort((a,b) => a.track-b.track || a.start-b.start)
  const duration = Math.max(BEATS_BAR, ...ordered.map(item => item.start + (patterns.find(p => p.id === item.pattern)?.bars ?? 1)*BEATS_BAR))
  const placement = ordered.find(item => item.id === beatPlacementId)
  const draft = beatDraft(placement ? 'placement' : 'place', placement?.id ?? '')
  const values = {...(placement ?? {pattern:pattern.id,start:Math.round(beatTicks(audioPosition())),track:0,muted:false,repeat:1}), track:(placement?.track ?? 0)+1, ...draft?.values}
  return `<section class="beat-card" id="beats-playlist" aria-label="Playlist">
    <div class="beat-section-title"><h3>Playlist</h3><button type="button" id="beats-placement-new" data-beats="placement-new">New placement</button></div>
    ${ordered.length ? `<div class="beat-playlist-items">${ordered.map(item => {
      const source = patterns.find(p => p.id === item.pattern)
      return `<button type="button" data-beats="placement" data-id="${escape(item.id)}" aria-pressed="${placement?.id === item.id}" class="${item.muted ? 'beat-muted' : ''}">
        <span><strong>${escape(source?.name ?? item.pattern)}</strong><small>Track ${item.track + 1} · ${beatPosition(item.start)}${item.muted ? ' · Muted' : ''}</small></span>
        <i aria-hidden="true"><b style="left:${100*item.start/duration}%;width:${100*(source?.bars ?? 1)*BEATS_BAR/duration}%"></b></i></button>`
    }).join('')}</div>` : '<p class="beat-hint">Place a pattern to build the mix. Until then, the first pattern plays on its own.</p>'}
    ${beatControls(placement ? 'placement' : 'place', placement?.id ?? '', placement ? 'Edit placement' : '',
      `<label>Pattern<select name="pattern">${!patterns.some(item=>item.id===values.pattern) ? '<option selected disabled value="">Unavailable pattern</option>' : ''}
      ${beatPatternOptions(patterns,values.pattern)}</select></label>` +
      beatInput('start','Start tick',values.start,0,4294967295) +
      beatInput('track','Track',values.track,1,16) +
      (placement ? `<label class="beat-mute"><input name="muted" type="checkbox" ${values.muted ? 'checked' : ''}>Mute placement</label>`
        : beatInput('repeat','Repeats',values.repeat,1,32)),
      (placement ? '<button type="button" data-beats="placement-seek">Seek to start</button><button type="button" data-beats="placement-remove">Remove placement</button>'
        : '<button type="button" data-beats="placement-here">Use playhead</button>'), placement ? 'Apply placement' : 'Place pattern')}
  </section>`
}

function renderBeats() {
  const stage = $('#beats-stage')
  const visible = mode === 'audio' && audioView === 'beats'
  stage.hidden = !visible
  $('#audio-stage').dataset.view = audioView
  $('#editor').dataset.audioView = audioView
  for (const view of ['clips','beats']) $('#audio-view-' + view).setAttribute('aria-pressed', String(audioView === view))
  if (!visible) return
  $('#inspector').classList.remove('show')
  const active = document.activeElement, activeId = stage.contains(active) && active.id
  const focusedField = stage.contains(active) && active.form?.id && active.name ? [active.form.id, active.name] : null
  const scroll = [...stage.querySelectorAll('.beat-grid-scroll')].map(node => node.scrollLeft)
  const sequence = sequenceState(), pattern = activeBeatPattern()
  if (beatPatternId !== pattern?.id) { beatPatternId = pattern?.id; beatBar = 0; beatNoteId = null }
  if (pattern) beatBar = Math.min(beatBar, pattern.bars - 1)
  const tempo = {bpm:sequence.bpm,swing:sequence.swing*100,...beatDraft('tempo')?.values}
  const orphan = [...beatDrafts.values()].some(draft => beatMissingDraft(draft,sequence))
  const patternFields = pattern && {...pattern,...beatDraft('pattern',pattern.id)?.values}
  const settingsOpen = stage.querySelector('.beat-pattern-info')?.open
  delete stage.dataset.step
  stage.innerHTML = `<div class="beat-topline">
    <div><h2>Beats</h2><p>Step sequencer and pattern playlist</p>
    <div class="beat-midi-actions"><button type="button" data-action="audio-open-midi">Open MIDI…</button>
      <button type="button" data-action="audio-add-midi">Add MIDI…</button></div></div>
    ${beatControls('tempo','','',beatInput('bpm','BPM',tempo.bpm,10,522,'any')+beatInput('swing','Swing %',tempo.swing,0,100,'any'))}
  </div>
  ${beatMessage ? `<p class="beat-status" role="status">${escape(beatMessage)}</p>` : ''}
  ${orphan ? '<p class="beat-status">An item with unsaved edits was removed. <button type="button" data-beats="discard-missing">Discard unavailable drafts</button></p>' : ''}
  ${!pattern ? `<div class="beat-empty"><h3>Create a pattern</h3><p>Start with one bar of drums, bass or keys.</p>
    <button type="button" id="beats-pattern-add" class="cta" data-beats="pattern-add">New pattern</button></div>` : `
    <input type="range" id="beats-scrub" aria-label="Scrub the mix" min="0" max="${audioLength()}" value="${audioPosition()}">
    <section class="beat-card" aria-label="Pattern editor">
      <div class="beat-pattern-nav">
        <label>Pattern<select id="beats-pattern-select">${beatPatternOptions(sequence.patterns,pattern.id)}</select></label>
        <button type="button" id="beats-pattern-add" data-beats="pattern-add">New pattern</button>
        <label>Bar<select id="beats-bar">${Array.from({length:pattern.bars},(_,i)=>`<option value="${i}" ${i===beatBar?'selected':''}>${i+1}</option>`).join('')}</select></label>
      </div>
      <details class="beat-pattern-info" ${settingsOpen || beatDraft('pattern',pattern.id) ? 'open' : ''}>
        <summary>Pattern settings</summary>
        ${beatControls('pattern',pattern.id,'',`<label>Name<input name="name" value="${escape(patternFields.name)}" required></label>`+
          beatInput('bars','Bars',patternFields.bars,1,16),`<button type="button" data-beats="pattern-remove" ${sequence.placements.some(item=>item.pattern===pattern.id)?'disabled title="Remove its playlist placements first"':''}>Remove pattern</button>`)}
      </details>
      <div class="beat-section-title"><h3>Drums</h3><small>16 steps · 1 bar</small></div>
      ${beatGrid(pattern,false)}
      <div class="beat-section-title beat-piano-controls"><h3>Piano roll</h3>
        <label>Sound<select id="beats-voice"><option value="keys" ${beatVoice==='keys'?'selected':''}>Keys</option><option value="bass" ${beatVoice==='bass'?'selected':''}>Bass</option></select></label>
        <label>Octave<select id="beats-octave">${Array.from({length:11},(_,i)=>`<option value="${i-1}" ${i-1===beatOctave?'selected':''}>${i-1}</option>`).join('')}</select></label></div>
      ${beatGrid(pattern,true)}
      ${beatNoteInspector(pattern)}
    </section>
    ${beatPlaylist(pattern,sequence)}`}`
  stage.querySelectorAll('.beat-grid-scroll').forEach((node,index)=>{ node.scrollLeft=scroll[index] ?? 0 })
  if (focusedField) document.getElementById(focusedField[0])?.elements[focusedField[1]]?.focus({preventScroll:true})
  else if (activeId) document.getElementById(activeId)?.focus({preventScroll:true})
  syncBeatsPlayhead()
}

function syncBeatsPlayhead() {
  const scrub = $('#beats-scrub')
  if (mode !== 'audio' || audioView !== 'beats' || !scrub) return
  const position = audioPosition(), tick = beatTicks(position), pattern = activeBeatPattern()
  if (document.activeElement !== scrub || audioPlayer) scrub.value = position
  const {patterns,placements} = sequenceState()
  const placed = placements.find(item => item.pattern === pattern.id && !item.muted &&
    tick >= item.start && tick < item.start + pattern.bars*BEATS_BAR)
  const local = placed ? tick - placed.start : !placements.length && patterns[0] === pattern ? tick : -1
  const step = local >= beatBar*BEATS_BAR && local < (beatBar+1)*BEATS_BAR ? Math.floor(local/BEATS_STEP)%16 : -1
  const stage = $('#beats-stage')
  if (stage.dataset.step === String(step)) return
  stage.dataset.step = step
  stage.querySelectorAll('.beat-cell.is-playing').forEach(cell=>cell.classList.remove('is-playing'))
  if (step >= 0) stage.querySelectorAll(`[data-step="${step}"]`).forEach(cell=>cell.classList.add('is-playing'))
}

function beatUniqueId(prefix, items) {
  let number = 1
  while (items.some(item => item.id === `${prefix}-${number}`)) number++
  return `${prefix}-${number}`
}

async function applyBeats(changes, revision, success) {
  if (mode !== 'audio' || audioView !== 'beats' || busy || revision !== doc.revision) return false
  beatMessage = ''
  const saved = await apply(changes, revision, error => { beatMessage = error })
  if (saved) success?.()
  renderBeats()
  return saved
}

function beatFormDraft(form) {
  const kind=form.dataset.beatForm, id=form.dataset.beatId, key=beatDraftKey(kind,id)
  const old = beatDrafts.get(key)
  const values = {...old?.values}
  if (kind === 'place') values.pattern ??= form.elements.pattern.value
  return {kind,id,key,revision:old?.revision ?? Number(form.dataset.revision),values}
}

function rememberBeatField(field) {
  const form = field.closest('[data-beat-form]')
  if (!form || !field.name) return
  const draft = beatFormDraft(form)
  draft.values[field.name] = field.type === 'checkbox' ? field.checked : field.value
  beatDrafts.set(draft.key,draft)
  form.querySelector('[data-beats=discard]').hidden = false
}

function submitBeatForm(event) {
  const form = event.target.closest('[data-beat-form]')
  if (!form) return
  event.preventDefault()
  const draft = beatFormDraft(form), {kind,id,key,revision} = draft, fields = form.elements
  if (beatMissingDraft(draft)) return
  const sequence = sequenceState(), pattern = activeBeatPattern(), note = activeBeatNote()
  const value = name => fields.namedItem(name).valueAsNumber
  let changes
  if (kind === 'tempo') changes = [{op:'set_tempo',bpm:value('bpm'),swing:value('swing')/100}]
  else if (kind === 'pattern' && pattern?.id === id) changes = [{op:'set_pattern',id,name:fields.name.value,bars:value('bars')}]
  else if (kind === 'note' && note && beatDraftKey(pattern.id,note.id) === id) {
    changes = [{op:'set_note',pattern:pattern.id,id:note.id,start:value('start'),length:value('length'),
      voice:fields.voice.value,key:value('key'),velocity:value('velocity')/100,pan:value('pan')}]
  } else if (kind === 'placement') changes = [{op:'set_placement',id,pattern:fields.pattern.value,start:value('start'),
    track:value('track')-1,muted:fields.muted.checked}]
  else if (kind === 'place') {
    const ids = [...sequence.placements], bars = sequence.patterns.find(item=>item.id===fields.pattern.value)?.bars
    if (!bars) return
    changes = Array.from({length:value('repeat')},(_,i)=>{
      const id = beatUniqueId('placement',ids)
      ids.push({id})
      return {op:'place_pattern',id,pattern:fields.pattern.value,start:value('start')+i*bars*BEATS_BAR,track:value('track')-1}
    })
  }
  if (changes) applyBeats(changes,revision,()=>{
    beatDrafts.delete(key)
    if (kind==='place') beatPlacementId=changes[0]?.id
  })
}

function beatMissingDraft(draft, sequence=sequenceState()) {
  if(draft.kind==='pattern')return !sequence.patterns.some(item=>item.id===draft.id)
  if (draft.kind==='place' || draft.kind==='placement') {
    return draft.kind==='placement' && !sequence.placements.some(item=>item.id===draft.id) ||
      draft.values.pattern && !sequence.patterns.some(item=>item.id===draft.values.pattern)
  }
  return draft.kind==='note'&&!sequence.patterns.some(item=>item.notes.some(note=>beatDraftKey(item.id,note.id)===draft.id))
}

function beatClick(event) {
  const button = event.target.closest('[data-beats]')
  if (!button || busy) return
  const action=button.dataset.beats, pattern=activeBeatPattern(), sequence=sequenceState(), note=activeBeatNote()
  const placement = sequence.placements.find(item=>item.id===beatPlacementId)
  if (action === 'pattern-add') {
    const id=beatUniqueId('pattern',sequence.patterns)
    applyBeats([{op:'add_pattern',id,name:`Pattern ${id.split('-').at(-1)}`,bars:1}],doc.revision,()=>{
      beatPatternId=id;beatBar=0;beatNoteId=null;beatFocus={}
    })
  } else if(action==='cell'&&pattern) {
    beatFocus[button.dataset.grid]=button.id
    if(button.dataset.note) { beatNoteId=button.dataset.note;renderBeats();return }
    const id=beatUniqueId('note',pattern.notes), start=beatBar*BEATS_BAR+Number(button.dataset.step)*BEATS_STEP
    applyBeats([{op:'add_note',pattern:pattern.id,id,voice:button.dataset.voice,start,length:BEATS_STEP,key:Number(button.dataset.key)}],
      doc.revision,()=>{beatNoteId=id})
  } else if (action === 'placement' || action === 'placement-new') {
    beatPlacementId=action==='placement'?button.dataset.id:null
    renderBeats()
  } else if (action==='placement-here') {
    const field=button.form.elements.start
    field.value=Math.round(beatTicks(audioPosition()))
    rememberBeatField(field)
  } else if(action==='placement-seek'&&placement) seekAudio(beatSamples(placement.start))
  else if(action==='discard-missing') {
    for(const [key,draft] of beatDrafts) if(beatMissingDraft(draft,sequence)) beatDrafts.delete(key)
    renderBeats()
  } else if (action==='review'||action==='discard') {
    const form=button.closest('[data-beat-form]'), target=beatFormDraft(form)
    if(action==='discard')beatDrafts.delete(target.key)
    else {target.revision=doc.revision;beatDrafts.set(target.key,target)}
    beatMessage=''
    renderBeats()
  } else if(action==='note-remove'&&note) {
    const key=beatDraftKey('note',beatDraftKey(pattern.id,note.id))
    if(beatDrafts.has(key)){beatMessage='Discard the note draft before removing it.';renderBeats();return}
    applyBeats([{op:'remove_note',pattern:pattern.id,id:note.id}],doc.revision,()=>{beatNoteId=null})
  } else if(action==='pattern-remove'&&pattern) {
    if(beatDraft('pattern',pattern.id)||[...beatDrafts.values()].some(draft=>draft.kind==='note'&&pattern.notes.some(n=>beatDraftKey(pattern.id,n.id)===draft.id))) {
      beatMessage='Discard edits to this pattern before removing it.';renderBeats();return
    }
    applyBeats([{op:'remove_pattern',id:pattern.id}],doc.revision)
  } else if(action==='placement-remove'&&placement) {
    if(beatDraft('placement',placement.id)){beatMessage='Discard the placement draft before removing it.';renderBeats();return}
    applyBeats([{op:'remove_placement',id:placement.id}],doc.revision,()=>{beatPlacementId=null})
  }
}

function setupBeats() {
  for (const view of ['clips','beats']) $('#audio-view-'+view).addEventListener('click',()=>setAudioView(view))
  const stage=$('#beats-stage')
  stage.addEventListener('click',beatClick)
  stage.addEventListener('input',event=>{
    if(event.target.id==='beats-scrub')seekAudio(event.target.valueAsNumber)
    else rememberBeatField(event.target)
  })
  stage.addEventListener('submit',submitBeatForm)
  stage.addEventListener('change',event=>{
    const {id,value}=event.target
    if(id==='beats-pattern-select'){beatPatternId=value;beatBar=0;beatNoteId=null;beatFocus={}}
    else if(id==='beats-note-select')beatNoteId=value || null
    else if(id==='beats-bar'){beatBar=Number(value);beatNoteId=null}
    else if(id==='beats-voice'){beatVoice=value;beatFocus.piano=null}
    else if(id==='beats-octave'){beatOctave=Number(value);beatFocus.piano=null}
    else return
    beatMessage=''
    renderBeats()
  })
  stage.addEventListener('keydown',event=>{
    const cell=event.target.closest('.beat-cell')
    if(!cell)return
    const delta={ArrowLeft:[-1,0],ArrowRight:[1,0],ArrowUp:[0,-1],ArrowDown:[0,1]}[event.key]
    if(!delta)return
    event.preventDefault();event.stopPropagation()
    const {grid,row,step}=cell.dataset
    const next=$(`#beats-${grid}-${Number(row)+delta[1]}-${Number(step)+delta[0]}`)
    if(next){cell.tabIndex=-1;next.tabIndex=0;beatFocus[grid]=next.id;next.focus()}
  })
}

const MIDI_IMPORT_BYTES = 8 * 1024 * 1024
let midiImport

function midiImportDialog() {
  return `<dialog id="midi-import-dialog" aria-labelledby="midi-import-title">
    <h2 id="midi-import-title">Import MIDI</h2>
    <form id="midi-import-form">
      <div class="midi-import-body">
        <div class="midi-import-file">
          <button type="button" id="midi-import-browse">${icon('folder-open')}Choose MIDI file…</button>
          <span id="midi-import-name" class="muted">.mid or .midi · up to 8 MiB</span>
          <input id="midi-import-file" type="file" accept=".mid,.midi,audio/midi,audio/x-midi" hidden>
        </div>
        <div class="midi-import-pair">
          <label>Destination<select id="midi-import-destination">
            <option value="open">New project</option><option value="append">Current project</option>
          </select></label>
          <label>Split patterns by<select id="midi-import-split">
            <option value="track">Track</option><option value="channel">Channel</option><option value="single">Single pattern</option>
          </select></label>
        </div>
        <fieldset id="midi-import-append" hidden disabled>
          <label>Pattern ID prefix<input id="midi-import-prefix" type="text" spellcheck="false" required></label>
          <div class="midi-import-position">
            <label>Start tick<input id="midi-import-start" type="number" min="0" max="4294967295" step="1" required></label>
            <button id="midi-import-playhead" type="button">Use playhead</button>
          </div>
        </fieldset>
        <p class="muted" id="midi-import-destination-note"></p>
        <section id="midi-import-summary" aria-label="MIDI preview" hidden></section>
      </div>
      <p id="midi-import-status" role="status" hidden></p>
      <div class="midi-import-actions">
        <button type="button" id="midi-import-review" hidden>Review latest</button>
        <button type="button" id="midi-import-cancel">Cancel</button>
        <button type="submit" id="midi-import-submit" class="cta" disabled>Open project</button>
      </div>
    </form>
  </dialog>`
}

function midiImportState() {
  const append = $('#midi-import-destination').value === 'append'
  return {append, split:$('#midi-import-split').value, prefix:$('#midi-import-prefix').value.trim(),
    start:$('#midi-import-start').valueAsNumber}
}

function midiImportSummary(summary) {
  const count = value => Number(value).toLocaleString()
  const ticks = Number(summary.duration_ticks)
  const sourcePatterns = Array.isArray(summary.patterns) ? summary.patterns : []
  const groups = Array.isArray(summary.groups) ? summary.groups.length : Number(summary.groups)
  const patterns = Array.isArray(summary.patterns) ? sourcePatterns.length : Number(summary.patterns)
  const labels = (Array.isArray(summary.group_summaries) ? summary.group_summaries : sourcePatterns)
    .map(item => typeof item === 'string' ? item : item.name ?? item.id).filter(Boolean)
  const warnings = Array.isArray(summary.warnings) ? summary.warnings.map(warning =>
    typeof warning === 'string' ? warning : warning.message ?? warning.text).filter(Boolean) : []
  return `<h3>File preview</h3><dl>
      <div><dt>Tempo</dt><dd>${count(summary.bpm)} BPM</dd></div>
      <div><dt>Duration</dt><dd>${Number((ticks/384).toFixed(2))} bars</dd></div>
      <div><dt>Notes</dt><dd>${count(summary.notes)}</dd></div>
      <div><dt>Patterns</dt><dd>${Number.isFinite(patterns) ? count(patterns) : count(groups)}</dd></div>
    </dl>
    ${labels.length ? `<p class="muted">${labels.slice(0,8).map(escape).join(' · ')}${labels.length > 8 ? ' · …' : ''}</p>` : ''}
    ${warnings.length ? `<ul>${warnings.map(warning=>`<li>${escape(warning)}</li>`).join('')}</ul>` : ''}`
}

function midiPrefixAvailable(prefix) {
  return Boolean(prefix) && !sequenceState().patterns.some(({id}) => id === prefix || id.startsWith(prefix + '-'))
    && !sequenceState().placements.some(({id}) => id === prefix || id.startsWith(prefix + '-'))
}

function midiPrefixDefault() {
  let index = 1
  while (!midiPrefixAvailable('midi-' + index)) index++
  return 'midi-' + index
}

function syncMidiImport() {
  const state = midiImport
  if (!state) return
  const {append, prefix, split} = midiImportState(), {working, file, preview, summary} = state
  const stale = append && state.revision !== doc.revision
  const blocked = !append && hasMediaImportDrafts()
  const conflict = append && prefix && !midiPrefixAvailable(prefix)
  const note = append ? doc.audio?.sequence
    ? `Keeps this project's ${sequenceState().bpm} BPM, swing, and existing audio. A beat is 96 ticks.`
    : 'Keeps existing audio and uses the MIDI tempo. A beat is 96 ticks.'
    : 'Opens as a separate project in Audio Beats.'
  $('#midi-import-destination-note').textContent = note
  $('#midi-import-name').textContent = file?.name ?? '.mid or .midi · up to 8 MiB'
  $('#midi-import-append').hidden = !append
  $('#midi-import-append').disabled = !append || working
  $('#midi-import-browse').disabled = $('#midi-import-destination').disabled =
    $('#midi-import-split').disabled = $('#midi-import-cancel').disabled = Boolean(working)
  const summaryNode = $('#midi-import-summary')
  summaryNode.hidden = !summary
  if (summary && state.drawn !== summary) {
    summaryNode.innerHTML = midiImportSummary(summary)
    state.drawn = summary
  }
  const status = $('#midi-import-status')
  status.textContent = state.error || (working ? append ? 'Adding MIDI…' : 'Opening project…'
    : preview ? 'Reading MIDI…'
      : stale ? 'The project changed. Review the latest revision before adding MIDI.'
        : blocked ? 'Save or discard active drafts before opening a new project.'
          : conflict ? 'Choose a prefix that is not already used by a pattern or placement.' : state.message || '')
  status.hidden = !status.textContent
  $('#midi-import-review').hidden = !stale
  $('#midi-import-review').disabled = Boolean(working)
  const submit = $('#midi-import-submit')
  submit.textContent = append ? 'Add to project' : 'Open project'
  submit.disabled = Boolean(!file || !summary || split !== state.split || preview || working || stale || blocked || conflict || busy)
}

function openMidiImport(control, append) {
  if (busy || importing || drag || midiImport) return
  const menu = $('#project-menu')
  if (menu.matches(':popover-open')) menu.hidePopover()
  midiImport = {opener:control, revision:doc.revision}
  const dialog = $('#midi-import-dialog'), form = $('#midi-import-form')
  form.reset()
  $('#midi-import-destination').value = append ? 'append' : 'open'
  $('#midi-import-split').value = 'track'
  $('#midi-import-prefix').value = midiPrefixDefault()
  $('#midi-import-start').value = Math.round(beatTicks(audioPosition()))
  dialog.showModal()
  syncMidiImport()
  $('.midi-import-body').scrollTop = 0
  $('#midi-import-browse').focus()
}

async function midiUpload(path, file, signal) {
  const response = await fetch(path, {method:'POST',
    headers:{'Content-Type':'audio/midi', 'X-Liris-Filename':encodeURIComponent(file.name)}, body:file, signal})
  try {
    return await jsonReply(response)
  } catch (error) {
    error.status = response.status
    throw error
  }
}

async function previewMidiImport() {
  const state = midiImport
  if (!state?.file || state.working) return
  state.preview?.abort()
  const {split} = midiImportState(), controller = new AbortController()
  state.preview = controller
  state.summary = null
  state.error = ''
  state.message = ''
  syncMidiImport()
  try {
    const summary = await midiUpload('/midi-info?' + new URLSearchParams({split}), state.file, controller.signal)
    if (controller.signal.aborted || midiImport !== state) return
    if (!Number.isFinite(summary.bpm) || !Number.isInteger(summary.notes) || !Number.isInteger(summary.duration_ticks))
      throw Error('Studio did not return a MIDI preview.')
    state.summary = summary
    state.split = split
  } catch (error) {
    if (!controller.signal.aborted && midiImport === state) state.error = error.message
  } finally {
    if (midiImport === state && state.preview === controller) {
      state.preview = null
      syncMidiImport()
    }
  }
}

async function chooseMidiImportFile(input) {
  const state = midiImport, file = input.files[0]
  input.value = ''
  if (!file || !state || state.working) return
  const selection = state.fileSelection = (state.fileSelection ?? 0) + 1
  state.preview?.abort()
  state.preview = null
  state.file = null
  state.summary = null
  state.error = ''
  if (file.size < 14 || file.size > MIDI_IMPORT_BYTES) {
    state.error = 'Choose a MIDI file of at most 8 MiB.'
    syncMidiImport()
    return
  }
  const header = new DataView(await file.slice(0,8).arrayBuffer())
  if (midiImport !== state || state.fileSelection !== selection) return
  if (header.getUint32(0) !== 0x4d546864) {
    state.error = 'Could not read the MIDI header. Choose a Standard MIDI File.'
    syncMidiImport()
    return
  }
  state.file = file
  previewMidiImport()
}

async function submitMidiImport(event) {
  event.preventDefault()
  const state = midiImport, {append, split, prefix, start} = midiImportState()
  if (!state?.summary || state.split !== split || state.working || state.preview || busy || importing ||
    append && (state.revision !== doc.revision || !midiPrefixAvailable(prefix)) || !append && hasMediaImportDrafts()) return
  if (append && !/^[a-zA-Z_][a-zA-Z0-9_.-]*$/.test(prefix)) {
    state.error = 'Start the ID prefix with a letter or underscore. Use letters, digits, underscores, dots or hyphens.'
    syncMidiImport()
    return
  }
  const baselineIds = new Set(sequenceState().patterns.map(item=>item.id))
  state.working = importing = busy = true
  state.error = ''
  syncMidiImport()
  let opened = false, appended = false
  try {
    const query = new URLSearchParams({split})
    if (append) {
      query.set('id',prefix);query.set('revision',state.revision);query.set('start',start)
      await midiUpload(projectPrefix + '/place-midi?' + query,state.file)
      appended = true
      await reloadState()
    } else {
      const projectInfo = await midiUpload('/import-midi?' + query,state.file)
      if (!/^\/projects\/[a-f0-9]{32}\/$/.test(projectInfo.url)) throw Error('Studio did not return a valid project.')
      opened = true
      location.assign(projectInfo.url + '#workspace=audio&view=beats')
    }
  } catch (error) {
    if (appended) state.error = 'MIDI was added. Close this dialog and reload to view the imported patterns.'
    else state.error = error.message
    if (error.status === 409) {
      state.revision = -1
      await reloadState().catch(()=>{})
    }
  } finally {
    state.working = importing = busy = false
    syncMidiImport()
  }
  if (!opened && appended && !state.error) {
    const added = sequenceState().patterns.filter(item=>!baselineIds.has(item.id))
    const selected = added.find(item=>item.id===prefix || item.id.startsWith(prefix+'-')) ?? added[0]
    if (selected) {
      beatPatternId=selected.id
      beatBar=0
      beatNoteId=null
      beatPlacementId=null
      beatFocus={}
    }
    $('#midi-import-dialog').close()
    if (mode === 'audio') {
      setAudioView('beats')
      panels()
    } else {
      audioView = 'beats'
      changeView('audio',activeBoard().id,'pushState')
    }
    $('#beats-pattern-select')?.focus()
  } else if (appended || opened) {
    // The server already created the edit/project. A retry would create a duplicate.
    state.summary = null
    syncMidiImport()
  }
}

function setupMidiImport() {
  const dialog = $('#midi-import-dialog'), form = $('#midi-import-form'), file = $('#midi-import-file')
  $('#midi-import-browse').addEventListener('click',()=>file.click())
  file.addEventListener('change',()=>chooseMidiImportFile(file))
  $('#midi-import-cancel').addEventListener('click',()=>dialog.close())
  $('#midi-import-playhead').addEventListener('click',()=>{
    $('#midi-import-start').value = Math.round(beatTicks(audioPosition()))
  })
  $('#midi-import-review').addEventListener('click',()=>{
    if (!midiImport || busy) return
    midiImport.revision = doc.revision
    midiImport.error = ''
    midiImport.message = 'Latest project reviewed. File and placement choices kept.'
    syncMidiImport()
    $('#midi-import-submit:not(:disabled)')?.focus()
  })
  form.addEventListener('submit',submitMidiImport)
  form.addEventListener('change',event=>{
    if (!midiImport || event.target === file) return
    midiImport.error = ''
    if (event.target.id === 'midi-import-split') previewMidiImport()
    else syncMidiImport()
  })
  $('#midi-import-prefix').addEventListener('input',()=>{
    if (!midiImport) return
    midiImport.error = ''
    syncMidiImport()
  })
  dialog.addEventListener('cancel',event=>{ if (midiImport?.working) event.preventDefault() })
  dialog.addEventListener('close',()=>{
    const state = midiImport
    midiImport = null
    state?.preview?.abort()
    if (document.activeElement?.id === 'beats-pattern-select') return
    const opener = state?.opener
    if (opener?.isConnected && opener.getClientRects().length) opener.focus({preventScroll:true})
    else if (mode === 'audio') {
      const button = [...document.querySelectorAll('#audio-stage [data-action=audio-open-midi], #audio-stage [data-action=audio-add-midi]')]
        .find(item=>item.getClientRects().length)
      const fallback = button ?? $('[popovertarget=project-menu]')
      fallback?.focus({preventScroll:true})
    } else $('[popovertarget=project-menu]')?.focus({preventScroll:true})
  })
}

function audioFiles() {
  return `<div class="audio-files" role="group" aria-label="WAV and AIFF files">
    <button type="button" data-action="audio-open">${icon('folder-open')}Open audio…</button>
    <button type="button" class="cta" data-action="audio-place">${icon('plus')}Place audio…</button>
    <button type="button" data-action="audio-open-midi">Open MIDI…</button>
    <button type="button" data-action="audio-add-midi">Add MIDI to Beats…</button>
    <span class="muted audio-file-formats">WAV · AIFF · AIFF-C</span>
  </div>`
}

function audioStage() {
  return `<section id="audio-stage" aria-label="Audio arrangement" hidden>
    <div class="audio-transport">
      ${button('audio-start', 'arrow-left', 'Go to start')}
      ${button('audio-play', 'play', 'Play mix')}
      <output id="audio-time" aria-label="Playhead time">0:00.000</output>
      <label class="audio-frame-label">Sample <input id="audio-frame" type="number" min="0" max="0" step="1" value="0"></label>
      <button type="button" data-action="audio-split" aria-label="Split clip at playhead" title="Split clip at playhead" disabled>${icon('columns-2')}Split</button>
      <span class="spacer"></span>
      <label class="audio-zoom-label">Zoom <select id="audio-zoom">
        <option value="1">Fit mix</option><option value="2">2×</option><option value="4">4×</option>
        <option value="8">8×</option><option value="16">16×</option><option value="64">64×</option>
      </select></label>
    </div>
    <div class="audio-view-toggle" role="group" aria-label="Audio view">
      <button type="button" id="audio-view-clips" aria-pressed="true">Clips</button>
      <button type="button" id="audio-view-beats" aria-pressed="false">Beats</button>
    </div>
    <div id="beats-stage" hidden></div>
    <div id="audio-empty" class="audio-empty" hidden>
      ${icon('waves')}<h2>No recorded clips</h2>
      <p class="muted">Open audio as its own project or place it at the playhead.</p>
      ${audioFiles()}
    </div>
    <div id="audio-arrangement" class="audio-scroll" hidden>
      <div id="audio-grid">
        <div class="audio-ruler">
          <input type="range" id="audio-scrub" min="0" max="0" step="1" value="0" aria-label="Scrub audio">
          <div id="audio-ticks" aria-hidden="true"></div>
        </div>
        <div id="audio-lanes"></div>
        <div id="audio-playhead" aria-hidden="true"></div>
      </div>
    </div>
  </section>${midiImportDialog()}`
}

function audioList() {
  return `<div class="panelhead"><h3>Clips</h3><span>${audioClips().length}</span></div>
    ${audioFiles()}<div class="audio-clip-list">${audioClips().map(clip => `<button type="button"
      data-action="audio-select:${escape(clip.id)}" aria-current="${clip.id === currentAudioClip()?.id}"
      title="${escape(audioName(clip))}">
      ${icon('waves')}<span><strong>${escape(audioName(clip))}</strong>
      <small>${audioTime(clip.start)} · ${clip.channels === 1 ? 'Mono' : 'Stereo'}</small></span>
      ${clip.locked ? icon('lock') : ''}</button>`).join('')}</div>`
}

const audioFields = {
  move: {label: 'Move', op: 'move_clip', keys: ['start']},
  trim: {label: 'Apply trim', op: 'trim_clip', keys: ['start', 'end']},
  gain: {label: 'Apply gain', op: 'set_clip', keys: ['gain_db']},
  fade: {keys: ['in_length', 'in_shape', 'out_length', 'out_shape']},
}
const fadeShapes = {
  linear: 'Linear', 'equal-power': 'Equal power', 's-curve': 'S-curve',
  exponential: 'Exponential', logarithmic: 'Logarithmic',
}
const fadeSides = ['in', 'out']
const clipHasDraft = clip => Object.keys(audioFields).some(key => audioDrafts.has(clip.id + ':' + key))
const canSplitClip = (clip, at) => clip && !clip.locked && !clip.linked_layer && at > clip.start
  && at < clip.start + clip.length && !clipHasDraft(clip)

function fadeControls(clip) {
  const id = escape(clip.id)
  const draft = audioDrafts.get(clip.id + ':fade')
  const revision = draft?.revision ?? doc.revision
  const stale = revision !== doc.revision
  return `<section class="block audio-fades" aria-label="Clip fades">
    <h3>Fades</h3>
    <form data-audio-edit="fade" data-id="${id}" data-revision="${revision}">
      <fieldset ${clip.locked ? 'disabled' : ''}>
        ${fadeSides.map(side => {
          const saved = clip['fade_' + side]
          const label = 'Fade ' + side
          const length = escape(draft?.values[side + '_length'] ?? saved?.length ?? 0)
          const shape = draft?.values[side + '_shape'] ?? saved?.shape ?? 'linear'
          return `<div class="fade-row">
            <div class="fade-row-heading"><strong>${label}</strong>
              <button type="button" data-action="audio-clear-fade:${side}" aria-label="Clear ${label.toLowerCase()}"
                ${saved && !draft ? '' : 'disabled'}>Clear</button></div>
            <div class="pair">
              <label class="field">${label} length (samples)
                <input type="number" name="${side}_length" min="0" max="${AUDIO_MAX_FRAME}" step="1" value="${length}" required></label>
              <label class="field">${label} curve
                <select name="${side}_shape" aria-label="${label} curve">${Object.entries(fadeShapes).map(([key, text]) =>
                  `<option value="${key}" ${shape === key ? 'selected' : ''}>${text}</option>`).join('')}</select></label>
            </div>
            ${stale ? `<p class="muted">Saved ${saved?.length ?? 0} samples · ${fadeShapes[saved?.shape ?? 'linear']}</p>` : ''}
          </div>`
        }).join('')}
        <div class="fade-actions">
          <button class="cta" type="submit">Apply fades</button>
          <button type="button" data-action="audio-discard-fades" ${draft ? '' : 'hidden'}>Discard changes</button>
        </div>
      </fieldset>
    </form>
    ${stale ? '<p class="muted" role="status">The clip changed while editing.</p><button type="button" data-action="audio-review:fade">Use latest clip</button>' : ''}
    <p class="muted">0 clears a fade. Lengths are limited to the clip.</p>
  </section>`
}

function audioInspector() {
  const clip = currentAudioClip()
  if (!clip) return '<div class="block muted">Open or place audio to edit its clip.</div>'
  const id = escape(clip.id)
  const section = (action, title, fields) => {
    const draft = audioDrafts.get(clip.id + ':' + action)
    const stale = draft && draft.revision !== doc.revision
    const pairedTiming = clip.linked_layer && action !== 'gain'
    return `<div class="block audio-edit"><h3>${title}</h3>
      <form data-audio-edit="${action}" data-id="${id}" data-revision="${draft?.revision ?? doc.revision}">
        <fieldset ${clip.locked || pairedTiming ? 'disabled' : ''}>
          <div class="pair">${fields.map(([key, label, initial]) => {
            const gain = key === 'gain_db'
            return `<label class="field">${label}<input name="${key}" type="number" ${gain
              ? 'min="-144" max="36" step="any"' : `min="0" max="${AUDIO_MAX_FRAME}" step="1"`}
              value="${escape(draft?.values[key] ?? initial)}" required></label>`
          }).join('')}</div>
          <button class="cta" type="submit">${audioFields[action].label}</button>
        </fieldset>
      </form>
      ${stale ? `<p class="muted" role="status">The clip changed while editing.</p>
        <p class="muted">Saved ${fields.map(([, label, value]) => `${label.toLowerCase()} ${value}`).join(' · ')}</p>
        <button type="button" data-action="audio-review:${action}">Use latest clip</button>` : ''}</div>`
  }
  return `<section class="block audio-clip-heading">
    <div class="line"><span class="audio-track-icon">${icon('waves')}</span><strong>${escape(audioName(clip))}</strong>
      <span class="spacer"></span>${button('audio-lock', clip.locked ? 'lock' : 'lock-open', clip.locked ? 'Unlock clip' : 'Lock clip')}</div>
    <p class="muted">${audioRate().toLocaleString()} Hz · ${clip.channels === 1 ? 'Mono' : 'Stereo'} · ${wavDepthLabels[clip.bit_depth ?? '16']}</p>
    <div class="audio-clip-actions">
      <button type="button" data-action="audio-mute" ${clip.locked ? 'disabled' : ''}>${clip.muted ? 'Unmute' : 'Mute'}</button>
      <button type="button" data-action="audio-delete" ${clip.locked || clip.linked_layer ? 'disabled' : ''}>${icon('trash-2')}Delete clip</button>
    </div>
    ${clip.locked ? '<p class="muted">Unlock the clip to edit it.</p>' : ''}
    ${clip.linked_layer ? `<aside id="audio-linked-status" class="audio-linked-status">
      <strong>Linked to ${escape(layers.has(clip.linked_layer) ? title(layers.get(clip.linked_layer)) : clip.linked_layer)}</strong>
      <p class="muted">Timing follows the picture. Unlink in Video to move, trim, split, or delete this clip separately.</p>
      <button type="button" data-action="audio-linked-video">Edit timing in Video</button>
    </aside>` : ''}
  </section>
  ${section('gain', 'Gain', [['gain_db', 'Gain (dB)', clip.gain_db]])}
  ${fadeControls(clip)}
  <details class="audio-precision"><summary>Position and trim</summary>
    ${section('move', 'Position', [['start', 'Start sample', clip.start]])}
    ${section('trim', 'Trim', [['start', 'Start sample', clip.start], ['end', 'End sample (exclusive)', clip.start + clip.length]])}
  </details>`
}

function wavSamples(buffer) {
  const bytes = new DataView(buffer)
  if (bytes.byteLength < 44 || bytes.getUint32(0) !== 0x52494646 || bytes.getUint32(8) !== 0x57415645) throw new Error('Invalid WAV')
  let format, channels, bitDepth, sampleRate, data
  for (let offset = 12; offset + 8 <= bytes.byteLength;) {
    const id = bytes.getUint32(offset), size = bytes.getUint32(offset + 4, true)
    const body = offset + 8
    if (body + size > bytes.byteLength) throw new Error('Invalid WAV chunk')
    if (id === 0x666d7420 && size >= 16) {
      format = bytes.getUint16(body, true)
      channels = bytes.getUint16(body + 2, true)
      sampleRate = bytes.getUint32(body + 4, true)
      bitDepth = bytes.getUint16(body + 14, true)
    } else if (id === 0x64617461) data = {offset: body, size}
    offset = body + size + (size & 1)
  }
  const sampleBytes = bitDepth / 8
  const supported = format === 1 && (bitDepth === 16 || bitDepth === 24) || format === 3 && bitDepth === 32
  if (!supported || !data || ![1, 2].includes(channels) || !sampleRate || data.size % (sampleBytes * channels)) {
    throw new Error('Unsupported WAV samples')
  }
  const read = bitDepth === 16 ? offset => bytes.getInt16(offset, true) / 32768
    : bitDepth === 24 ? offset => (bytes.getUint8(offset) | bytes.getUint8(offset + 1) << 8
      | bytes.getInt8(offset + 2) << 16) / 8388608
      : offset => bytes.getFloat32(offset, true)
  return {channels, sampleRate, frames: data.size / (sampleBytes * channels),
    sample: (frame, channel) => read(data.offset + (frame * channels + channel) * sampleBytes)}
}

function decodeWaveform(buffer) {
  const {frames, channels, sample} = wavSamples(buffer)
  const stride = Math.max(1, Math.ceil(frames / 32768))
  const bins = Math.ceil(frames / stride), low = new Float32Array(bins), high = new Float32Array(bins)
  for (let frame = 0; frame < frames; frame++) {
    const bin = Math.floor(frame / stride)
    for (let channel = 0; channel < channels; channel++) {
      const value = Math.max(-1, Math.min(1, sample(frame, channel)))
      if (value < low[bin]) low[bin] = value
      if (value > high[bin]) high[bin] = value
    }
  }
  return {low, high, stride}
}

async function decodeMix(blob) {
  const {channels, sampleRate, frames, sample} = wavSamples(await blob.arrayBuffer())
  const buffer = audioContext.createBuffer(channels, frames, sampleRate)
  for (let channel = 0; channel < channels; channel++) {
    const output = buffer.getChannelData(channel)
    for (let frame = 0; frame < frames; frame++) output[frame] = sample(frame, channel)
  }
  return buffer
}

function waveform(asset) {
  if (typeof asset !== 'string' || !/^[a-f0-9]{64}$/.test(asset)) return Promise.reject(new Error('Invalid audio asset'))
  if (!waveformCache.has(asset)) {
    const load = waveformQueue.then(async () => {
      const response = await fetch(`${projectPrefix}/assets/${asset}.wav`)
      if (!response.ok) throw new Error('Audio waveform unavailable')
      return decodeWaveform(await response.arrayBuffer())
    })
    waveformQueue = load.catch(() => {})
    waveformCache.set(asset, load)
    load.catch(() => waveformCache.delete(asset))
  }
  return waveformCache.get(asset)
}

function fadeCurve(shape, t) {
  if (shape === 'equal-power') return Math.sin(Math.PI * t / 2)
  if (shape === 's-curve') return (1 - Math.cos(Math.PI * t)) / 2
  if (shape === 'exponential') return t ** 3
  if (shape === 'logarithmic') return 1 - (1 - t) ** 3
  return t
}

function clipEnvelope(clip, sample) {
  const {fade_in: start, fade_out: end, length} = clip
  const gain = at => (start?.length ? fadeCurve(start.shape, Math.min(1, at / start.length)) : 1)
    * (end?.length ? fadeCurve(end.shape, Math.min(1, (length - at) / end.length)) : 1)
  const windowStart = Math.floor((clip.start + sample) / 32) * 32 - clip.start
  const first = Math.max(0, windowStart), last = Math.min(length - 1, windowStart + 31)
  const firstGain = gain(first)
  if (first === last) return firstGain
  return firstGain + (gain(last) - firstGain) * (sample - first) / (last - first)
}

async function paintWaveform(canvas, clip) {
  try {
    const {low, high, stride} = await waveform(clip.asset)
    if (!canvas.isConnected || mode !== 'audio') return
    const ctx = canvas.getContext('2d')
    const {width, height} = canvas
    ctx.clearRect(0, 0, width, height)
    const center = height / 2
    const faded = Boolean(clip.fade_in || clip.fade_out)
    const envelope = faded ? Array.from({length: width}, (_, x) =>
      clipEnvelope(clip, Math.round(x * (clip.length - 1) / (width - 1)))) : null
    ctx.strokeStyle = '#d6ffff'
    ctx.beginPath()
    for (let x = 0; x < width; x++) {
      const first = Math.floor((clip.offset + x * clip.length / width) / stride)
      const last = Math.min(low.length, Math.ceil((clip.offset + (x + 1) * clip.length / width) / stride))
      let bottom = 0, top = 0
      for (let bin = first; bin < last; bin++) {
        bottom = Math.min(bottom, low[bin])
        top = Math.max(top, high[bin])
      }
      const fade = envelope?.[x] ?? 1
      ctx.moveTo(x + .5, center - top * center * fade)
      ctx.lineTo(x + .5, center - bottom * center * fade + 1)
    }
    ctx.stroke()
    if (envelope) {
      ctx.strokeStyle = '#ffd497'
      ctx.lineWidth = 1.5
      ctx.beginPath()
      envelope.forEach((gain, x) => {
        const y = center - gain * (center - 2)
        if (x === 0) ctx.moveTo(x + .5, y)
        else ctx.lineTo(x + .5, y)
      })
      ctx.stroke()
    }
  } catch {
    if (canvas.isConnected) canvas.parentElement.classList.add('wave-unavailable')
  }
}

function renderAudioLanes() {
  const clips = audioClips(), end = audioLength(), selected = currentAudioClip()
  const lanes = $('#audio-lanes')
  const stage = $('#audio-stage')
  renderBeats()
  $('#audio-empty').hidden = audioView === 'beats' || Boolean(clips.length)
  $('#audio-arrangement').hidden = audioView === 'beats' || !clips.length
  for (const id of waveformCache.keys()) if (!clips.some(clip => clip.asset === id)) waveformCache.delete(id)
  lanes.innerHTML = clips.map(clip => `<div class="audio-lane">
    <button type="button" class="audio-wave ${clip.muted ? 'muted-clip' : ''}" data-action="audio-select:${escape(clip.id)}"
      aria-label="Select clip ${escape(audioName(clip))}" aria-current="${clip.id === selected?.id}"
      style="--clip-start:${100 * clip.start / end}%;--clip-width:${100 * clip.length / end}%">
      <canvas width="512" height="42" aria-hidden="true"></canvas><span>${escape(audioName(clip))}</span></button>
    </div>`).join('')
  lanes.querySelectorAll('canvas').forEach((canvas, index) => paintWaveform(canvas, clips[index]))
  stage.dataset.zoom = audioZoom
  $('#audio-grid').style.setProperty('--audio-zoom', audioZoom)
  $('#audio-ticks').replaceChildren(...Array.from({length: 5}, (_, index) => {
    const label = document.createElement('span')
    label.textContent = audioTime(Math.round(end * index / 4))
    return label
  }))
  syncAudioTransport()
}

function audioPosition() {
  if (!audioPlayer) return audioHead
  return Math.min(audioLength(), audioPlayer.offset + Math.floor(Math.max(0, audioContext.currentTime - audioPlayer.time) * audioRate()))
}

function syncAudioTransport() {
  const end = audioLength()
  const position = audioPosition()
  $('#audio-time').textContent = audioTime(position)
  for (const id of ['audio-frame', 'audio-scrub']) {
    const input = $('#' + id)
    input.max = end
    input.disabled = end === 0
    if (document.activeElement !== input || audioPlayer) input.value = position
  }
  const progress = end ? position / end : 0
  $('#audio-playhead').style.left = 100 * progress + '%'
  if (audioPlayer && audioZoom > 1) {
    const view = $('#audio-arrangement'), x = $('#audio-grid').clientWidth * progress
    if (x < view.scrollLeft || x >= view.scrollLeft + view.clientWidth - 2) view.scrollLeft = x - view.clientWidth / 4
  }
  const play = $('#audio-stage [data-action="audio-play"]')
  const state = audioStarting ? 'Cancel playback' : audioPlayer ? 'Pause mix' : 'Play mix'
  play.disabled = !end
  if (play.getAttribute('aria-label') !== state) {
    play.setAttribute('aria-label', state)
    play.title = state
    play.innerHTML = audioPlayer ? '<span class="pause-bars" aria-hidden="true"></span>' : icon(audioStarting ? 'x' : 'play')
  }
  $('#audio-bounce').disabled = audioView !== 'beats' && !end && !sequenceState().patterns.length
  if ($('#audio-bounce-export').matches(':popover-open') && audioExportStateRevision !== doc.revision) {
    syncMidiPatternOptions()
    updateAudioBounce()
  }
  $('#audio-stage [data-action="audio-start"]').disabled = !end
  const split = $('#audio-stage [data-action="audio-split"]'), clip = currentAudioClip()
  split.disabled = busy || !canSplitClip(clip, position)
  split.title = clip?.locked ? 'Unlock this clip to split' : clip && clipHasDraft(clip)
    ? 'Apply or discard clip edits before splitting' : split.disabled ? 'Move the playhead inside the selected clip' : 'Split clip at playhead'
  $('#audio-zoom').disabled = !end
  syncBeatsPlayhead()
}

function stopAudio(updateControls = true) {
  audioStarting?.abort()
  audioStarting = null
  if (audioPlayer) {
    audioHead = audioPosition()
    const player = audioPlayer
    audioPlayer = null
    cancelAnimationFrame(player.request)
    player.source.onended = null
    player.source.stop()
    player.source.disconnect()
  }
  if (updateControls && doc && mode === 'audio') syncAudioTransport()
}

function seekAudio(position) {
  if (mode !== 'audio' || !Number.isFinite(position)) return
  stopAudio(false)
  audioHead = Math.min(audioLength(), Math.max(0, Math.trunc(position)))
  syncAudioTransport()
}

async function audioSignature(file) {
  const header = new DataView(await file.slice(0, 12).arrayBuffer())
  if (header.byteLength < 12) return ''
  const container = header.getUint32(0), type = header.getUint32(8)
  if (container === 0x52494646 && type === 0x57415645) return 'wav'
  if (container === 0x464f524d && type === 0x41494646) return 'aiff'
  if (container === 0x464f524d && type === 0x41494643) return 'aifc'
  return ''
}

async function readAudioMix(path, signal, format, bitDepth) {
  const label = format === 'aiff' ? 'AIFF' : 'WAV'
  const response = await fetch(projectPrefix + path, {signal})
  if (!response.ok) {
    const error = await response.json().catch(() => null)
    throw Object.assign(new Error(error?.error || `${label} bounce failed (HTTP ${response.status})`), {status: response.status})
  }
  const blob = await response.blob()
  const signature = await audioSignature(blob)
  const expected = format === 'aiff' && bitDepth === '32f' ? 'aifc' : format
  if (blob.type.split(';')[0] !== 'audio/' + format || signature !== expected) {
    throw new Error(`Studio did not receive a valid ${label} mix`)
  }
  return blob
}

const readWav = (path, signal) => readAudioMix(path, signal, 'wav')

function readBounce(revision, signal, bitDepth = audioLength() <= wavMaxFrames('32f') ? '32f' : '16') {
  const query = new URLSearchParams({revision, bit_depth: bitDepth})
  return readWav('/bounce.wav?' + query, signal)
}

function saveDownload(blob, filename) {
  const url = URL.createObjectURL(blob)
  const link = document.createElement('a')
  link.href = url
  link.download = filename
  document.body.append(link)
  link.click()
  link.remove()
  setTimeout(() => URL.revokeObjectURL(url), 60_000)
}

async function toggleAudio() {
  if (audioPlayer || audioStarting) { stopAudio(); return }
  if (mode !== 'audio' || !audioLength()) return
  const revision = doc.revision
  const controller = new AbortController()
  audioStarting = controller
  syncAudioTransport()
  try {
    audioContext ||= new AudioContext()
    await audioContext.resume()
    if (!audioMix || audioMix.revision !== revision) {
      const blob = await readBounce(revision, controller.signal)
      const buffer = await decodeMix(blob)
      if (controller.signal.aborted || mode !== 'audio' || doc.revision !== revision) return
      audioMix = {revision, buffer}
    }
    if (controller.signal.aborted || mode !== 'audio' || doc.revision !== revision) return
    if (audioHead >= audioLength()) audioHead = 0
    const source = audioContext.createBufferSource()
    source.buffer = audioMix.buffer
    source.connect(audioContext.destination)
    const player = {source, offset: audioHead, time: audioContext.currentTime, request: 0}
    audioPlayer = player
    source.onended = () => {
      if (audioPlayer !== player) return
      audioPlayer = null
      source.disconnect()
      audioHead = audioLength()
      syncAudioTransport()
    }
    source.start(0, audioHead / audioRate())
    const tick = () => {
      if (audioPlayer !== player) return
      syncAudioTransport()
      player.request = requestAnimationFrame(tick)
    }
    player.request = requestAnimationFrame(tick)
  } catch (error) {
    if (!controller.signal.aborted) say(error.message || 'The saved mix could not be played')
  } finally {
    if (audioStarting === controller) audioStarting = null
    if (mode === 'audio') syncAudioTransport()
  }
}

const audioBounceLabel = (format, depth) => format === 'wav' ? 'WAV' : depth === '32f' ? 'AIFF-C' : 'AIFF'
let audioExportRevision, audioExportStateRevision, audioMidiPattern = ''

function syncMidiPatternOptions() {
  const select = $('#audio-midi-pattern'), sequence = sequenceState()
  const options = [new Option(sequence.placements.length ? 'Playlist' : 'First pattern', ''),
    ...sequence.patterns.map(pattern => new Option(pattern.name, pattern.id))]
  if (audioMidiPattern && !sequence.patterns.some(pattern => pattern.id === audioMidiPattern)) {
    const missing = new Option('Selected pattern was removed', audioMidiPattern)
    missing.disabled = true
    options.push(missing)
  }
  const key = JSON.stringify(options.map(option => [option.value, option.text, option.disabled]))
  if (select.dataset.options !== key) {
    select.replaceChildren(...options)
    select.dataset.options = key
  }
  select.value = audioMidiPattern
}

function audioExportOptions() {
  const format = $('#audio-bounce-format').value, mixEnd = audioLength()
  if (format === 'midi') {
    const sequence = sequenceState(), pattern = audioMidiPattern
    const options = {timing:$('#audio-midi-timing').value, split:$('#audio-midi-split').value, drums:$('#audio-midi-drums').value}
    if (pattern) options.pattern = pattern
    const byId = new Map(sequence.patterns.map(item => [item.id,item]))
    const sources = pattern ? [byId.get(pattern)] : sequence.placements.length
      ? sequence.placements.filter(item => !item.muted).map(item => byId.get(item.pattern))
      : [sequence.patterns[0]]
    const warning = !sequence.patterns.length ? 'Create a pattern in Beats to export MIDI.'
      : pattern && !byId.has(pattern) ? 'Choose an available pattern.'
        : !sources.some(item => item?.notes.some(note => note.velocity > 0))
          ? 'No audible notes in this source. Choose a pattern with notes or unmute a playlist placement.' : ''
    return {format, label:'MIDI', options, warning, note:'MIDI contains editable pattern notes and tempo. Recorded clips are omitted.'}
  }
  if (format === 'stems') {
    const startField = $('#audio-stems-start'), endField = $('#audio-stems-end')
    const start = startField.value === '' ? 0 : startField.valueAsNumber
    const end = endField.value === '' ? mixEnd : endField.valueAsNumber
    const depth = $('#audio-stems-depth').value, group = $('#audio-stems-group').value
    const options = {group, bit_depth:depth}
    if (startField.value !== '') options.start = start
    if (endField.value !== '') options.end = end
    const frames = end-start
    const {patterns, placements} = sequenceState()
    const byId = new Map(patterns.map(item => [item.id,item]))
    const arranged = placements.length ? placements.map(item => byId.get(item.pattern)) : patterns.slice(0,1)
    const groups = group === 'track' ? (placements.length ? new Set(placements.map(item=>item.track)).size : arranged.length)
      : new Set(arranged.flatMap(item => item?.notes.map(note => note.voice) ?? [])).size
    const stemCount = groups + audioClips().length
    const aggregate = stemCount * (frames * 2 * wavSampleBytes[depth] + (depth === '32f' ? 56 : 44))
    const warning = !mixEnd ? 'Add a pattern or clip to export stems.'
      : !stemCount ? 'Add notes, place an audio clip, or group by playlist track.'
      : !startField.checkValidity() || !endField.checkValidity() ? 'Enter whole sample frames within the available limits.'
        : frames <= 0 ? 'Enter an end sample after the start.'
          : frames > wavMaxFrames(depth) ? 'Each WAV can be up to 32 MiB. Shorten the range or choose a lower bit depth.'
            : aggregate > 128 * 1024 * 1024 ? 'The WAVs exceed 128 MiB combined. Shorten the range or choose a lower bit depth.' : ''
    return {format, label:'stems ZIP', options, warning, frames, stemCount,
      note:'ZIP with stereo WAVs, one per clip and per voice or track. Muted sources are silent. ZIP limit 64 MiB.'}
  }
  const depth = $('#audio-bounce-depth').value
  const label = audioBounceLabel(format, depth)
  return {format, label, depth, options:{bit_depth:depth}, frames:mixEnd,
    warning: !mixEnd ? 'Add a pattern or clip to export a mix.' :
      mixEnd > audioBounceMaxFrames(format, depth) ? 'This mix exceeds 32 MiB at this depth. Choose a lower depth.' : '',
    note: label === 'AIFF-C' ? '32-bit float uses the AIFF-C container.' : ''}
}

function updateAudioBounce() {
  const {format, label, warning, frames, note, stemCount} = audioExportOptions()
  audioExportStateRevision = doc.revision
  const stale = (format === 'midi' || format === 'stems') && audioExportRevision !== doc.revision
  const downloading = Boolean(audioDownload)
  const info = $('#audio-bounce-info'), help = $('#audio-bounce-format-note'), limit = $('#audio-bounce-limit')
  const depth = $('#audio-bounce-depth')
  depth.closest('label').hidden = format === 'midi' || format === 'stems'
  depth.disabled = downloading || depth.closest('label').hidden
  $('#audio-bounce-format').disabled = downloading
  $('#audio-midi-fields').hidden = format !== 'midi'
  $('#audio-stems-fields').hidden = format !== 'stems'
  $('#audio-midi-fields').disabled = downloading || format !== 'midi'
  $('#audio-stems-fields').disabled = downloading || format !== 'stems'
  $('#audio-stems-end').placeholder = String(audioLength())
  info.textContent = frames > 0 ? `${stemCount ? `${stemCount} ${stemCount === 1 ? 'stem' : 'stems'} · ` : ''}${frames.toLocaleString()} sample frames · ${audioRate().toLocaleString()} Hz stereo` : ''
  info.hidden = !info.textContent
  help.hidden = !note
  help.textContent = note
  limit.textContent = stale ? 'The project changed. Review the saved revision before exporting.' : warning
  limit.hidden = !limit.textContent
  const review = $('#audio-bounce-review')
  review.hidden = !stale
  review.disabled = downloading
  const control = $('#audio-bounce-download')
  if (!downloading) {
    const text = 'Download ' + label
    if (control.dataset.label !== text) {
      control.innerHTML = icon('download') + text
      control.dataset.label = text
    }
  }
  control.disabled = downloading || stale || Boolean(warning)
}

function setupAudioBounce() {
  const popover = $('#audio-bounce-export')
  popover.addEventListener('beforetoggle', event => {
    if (event.newState === 'open') {
      audioExportRevision = doc.revision
      syncMidiPatternOptions()
      $('#audio-bounce-error').hidden = true
      updateAudioBounce()
    } else audioDownload?.abort()
  })
  const form = $('#audio-bounce-form')
  form.addEventListener('change', event => {
    if (event.target.id === 'audio-midi-pattern') audioMidiPattern = event.target.value
    $('#audio-bounce-error').hidden = true
    updateAudioBounce()
  })
  form.addEventListener('input', event => {
    if (event.target.matches('#audio-stems-start,#audio-stems-end')) updateAudioBounce()
  })
  form.addEventListener('submit', downloadBounce)
  $('#audio-bounce-review').addEventListener('click', () => {
    if (audioDownload) return
    audioExportRevision = doc.revision
    syncMidiPatternOptions()
    $('#audio-bounce-error').hidden = true
    updateAudioBounce()
    $('#audio-bounce-download:not(:disabled)')?.focus()
  })
  $('#audio-bounce-cancel').addEventListener('click', () => audioDownload?.abort())
}

async function readAudioPackage(format, query, signal) {
  const midi = format === 'midi', path = midi ? '/export.mid' : '/stems.zip'
  const response = await fetch(projectPrefix + path + '?' + query, {signal})
  if (!response.ok) {
    const error = await response.json().catch(() => null)
    throw Object.assign(new Error(error?.error || `Audio export failed (HTTP ${response.status})`), {status:response.status})
  }
  const blob = await response.blob()
  const header = new DataView(await blob.slice(0,14).arrayBuffer())
  const valid = midi ? header.byteLength === 14 && header.getUint32(0) === 0x4d546864 &&
    header.getUint32(4) === 6 && header.getUint16(8) <= 1 && header.getUint16(10) > 0
    : header.byteLength >= 4 && header.getUint32(0) === 0x504b0304
  if (!valid || blob.type.split(';')[0] !== (midi ? 'audio/midi' : 'application/zip'))
    throw new Error(midi ? 'Studio did not receive a valid MIDI file.' : 'Studio did not receive a valid stems ZIP.')
  const filename = /filename="([a-z0-9][a-z0-9._-]*)"/i.exec(response.headers.get('Content-Disposition') ?? '')?.[1]
  return {blob, filename}
}

async function downloadBounce(event) {
  event.preventDefault()
  const {format, label, depth, options, warning} = audioExportOptions()
  const packageExport = format === 'midi' || format === 'stems'
  if (warning || audioDownload || mode !== 'audio' || packageExport && audioExportRevision !== doc.revision) return
  const controller = new AbortController()
  const popover = $('#audio-bounce-export'), form = event.currentTarget
  const error = $('#audio-bounce-error'), cancel = $('#audio-bounce-cancel'), control = form.querySelector('[type=submit]')
  audioDownload = controller
  error.hidden = true
  cancel.hidden = false
  form.setAttribute('aria-busy', 'true')
  control.textContent = `Exporting ${label}…`
  delete control.dataset.label
  updateAudioBounce()
  cancel.focus()
  try {
    const query = new URLSearchParams({revision:doc.revision,...options})
    const file = packageExport ? await readAudioPackage(format, query, controller.signal)
      : {blob:await readAudioMix(`/bounce.${format}?` + query, controller.signal, format, depth)}
    if (controller.signal.aborted || mode !== 'audio') return
    const name = project.filename.replace(/\.(svg|wav|aiff?|aifc)$/i, '')
    const suffix = format === 'midi' ? '.mid' : format === 'stems' ? '-stems.zip' : '.' + format
    saveDownload(file.blob, file.filename || name + suffix)
    popover.hidePopover()
    $('#audio-bounce').focus()
  } catch (failure) {
    if (!controller.signal.aborted) {
      error.textContent = failure.message || `${label} export failed.`
      error.hidden = false
      if (failure.status === 409 && packageExport) {
        audioExportRevision = -1
        await reloadState().catch(() => {})
      }
    }
  } finally {
    audioDownload = null
    form.removeAttribute('aria-busy')
    cancel.hidden = true
    if (mode === 'audio') {
      syncAudioTransport()
      if (popover.matches(':popover-open')) {
        updateAudioBounce()
        const focus = $('#audio-bounce-review:not([hidden]):enabled') || control
        focus.focus()
      }
    }
  }
}

function nextAudioId() {
  let suffix = 1
  while (audioClips().some(clip => clip.id === 'clip-' + suffix)) suffix++
  return 'clip-' + suffix
}

function chooseAudioFile(action) {
  if (busy || importing || drag) return
  const menu = $('#project-menu')
  if (menu.matches(':popover-open')) menu.hidePopover()
  if (action === 'audio-open') $('#open-wav-file').click()
  else {
    audioPlacement = {id: nextAudioId(), start: Math.floor(audioPosition()), revision: doc.revision}
    $('#place-wav-file').click()
  }
}

async function loadAudioFile(event, place) {
  const input = event.currentTarget
  const file = input.files[0]
  input.value = ''
  const placement = audioPlacement
  if (place) audioPlacement = null
  if (!file || importing || busy || place && !placement) return
  if (!file.size || file.size > AUDIO_FILE_MAX_BYTES) { say('Choose a WAV or AIFF file of at most 16 MiB.'); return }
  importing = true
  let placing = false
  try {
    const signature = await audioSignature(file)
    if (!signature) { say('Could not read the audio header. Choose a WAV, AIFF or AIFF-C file.'); return }
    if (busy || drag) return
    const format = signature === 'wav' ? 'wav' : 'aiff'
    const options = {method: 'POST', headers: {'Content-Type': 'audio/' + format}, body: file}
    if (!place) {
      options.headers['X-Liris-Filename'] = encodeURIComponent(file.name)
      const created = await request('/import-' + format, options)
      if (!/^\/projects\/[a-f0-9]{32}\/$/.test(created.url)) throw new Error('Studio did not return a valid project')
      location.assign(created.url + '#workspace=audio')
    } else {
      busy = placing = true
      connection('Placing audio…')
      let placed = false
      try {
        await request(projectPrefix + '/place-' + format + '?' + new URLSearchParams(placement), options)
        audioClipId = placement.id
        placed = true
      } catch (error) {
        say(error.message)
      }
      await reloadState()
      if (placed && audioClips().some(clip => clip.id === placement.id)) {
        if (mode === 'audio') setAudioView('clips')
        else {
          audioView = 'clips'
          changeView('audio', activeBoard().id, 'pushState')
        }
      }
      connection('Saved locally')
    }
  } catch (error) {
    say(error.message)
    if (place) connection('Disconnected', true)
  } finally {
    importing = false
    if (placing) busy = false
  }
}

async function splitAudioClip() {
  if (busy) return
  const at = audioPosition(), clip = currentAudioClip()
  if (!canSplitClip(clip, at)) return
  const nextId = nextAudioId()
  stopAudio(false)
  audioHead = at
  if (await apply([{op: 'split_clip', id: clip.id, new_id: nextId, at}], doc.revision)) {
    audioClipId = nextId
    panels()
    $('#audio-lanes').querySelector(`[data-action="audio-select:${CSS.escape(nextId)}"]`)?.focus({preventScroll: true})
  }
  if (mode === 'audio') syncAudioTransport()
}

function clearAudioFade(side, clip) {
  if (busy || clip.locked || !fadeSides.includes(side) || !clip['fade_' + side]
    || audioDrafts.has(clip.id + ':fade')) return
  apply([{op: 'fade_clip', id: clip.id, side, length: 0}], doc.revision)
}

async function audioAction(action, value, control) {
  if (action === 'audio-open-midi' || action === 'audio-add-midi') { openMidiImport(control, action === 'audio-add-midi'); return }
  if (action === 'audio-open' || action === 'audio-place') { chooseAudioFile(action); return }
  if (mode !== 'audio') return
  const clip = currentAudioClip()
  if (action === 'audio-start') seekAudio(0)
  else if (action === 'audio-play') toggleAudio()
  else if (action === 'audio-split') splitAudioClip()
  else if (action === 'audio-linked-video' && clip?.linked_layer && !busy) {
    const id = clip.linked_layer
    if (!layers.has(id)) return
    if (doc.selection !== id && !await apply([{op: 'select', id}], doc.revision)) return
    if (mode !== 'audio') return
    focusedGroup = null
    tab = 'design'
    changeView('video', activeBoard().id, 'pushState')
    $('#inspector').classList.add('show')
    $('#video-link')?.scrollIntoView({block: 'nearest'})
    $('#video-link [data-action="video-link-remove"]')?.focus({preventScroll: true})
  }
  else if (action === 'audio-clear-fade' && clip) clearAudioFade(value, clip)
  else if (action === 'audio-discard-fades' && clip) {
    audioDrafts.delete(clip.id + ':fade')
    panels()
  } else if (action === 'audio-select' && audioClips().some(item => item.id === value)) {
    audioClipId = value
    panels()
  } else if (action === 'audio-review' && clip) {
    const draft = audioDrafts.get(clip.id + ':' + value)
    if (draft) draft.revision = doc.revision
    panels()
  } else if (clip && !busy) {
    const id = clip.id
    if (action === 'audio-lock') apply([{op: 'set_clip', id, locked: !clip.locked}])
    else if (!clip.locked && action === 'audio-mute') apply([{op: 'set_clip', id, muted: !clip.muted}])
    else if (!clip.locked && !clip.linked_layer && action === 'audio-delete') apply([{op: 'remove_clip', id}])
  }
}

function rememberAudioEdit(input) {
  const form = input.closest('[data-audio-edit]')
  if (!form || !audioFields[form.dataset.audioEdit]?.keys.includes(input.name)) return false
  const key = form.dataset.id + ':' + form.dataset.audioEdit
  const prior = audioDrafts.get(key)
  audioDrafts.set(key, {revision: prior?.revision ?? Number(form.dataset.revision),
    values: {...prior?.values, [input.name]: input.value}})
  if (form.dataset.audioEdit === 'fade') {
    form.querySelector('[data-action="audio-discard-fades"]').hidden = false
    for (const control of form.querySelectorAll('[data-action^="audio-clear-fade:"]')) control.disabled = true
  }
  syncAudioTransport()
  return true
}

async function editAudioClip(form) {
  const clip = currentAudioClip(), id = form.dataset.id, action = form.dataset.audioEdit
  if (mode !== 'audio' || busy || !clip || id !== clip.id || clip.locked) return
  if (clip.linked_layer && (action === 'move' || action === 'trim')) {
    say('Unlink the clip in Video to edit its timing separately.')
    return
  }
  const revision = Number(form.dataset.revision)
  if (revision !== doc.revision) { say('Review the latest clip before applying edits'); return }
  const fields = audioFields[action], changes = []
  if (action === 'fade') {
    for (const side of fadeSides) {
      const input = form.elements[side + '_length']
      const length = input.valueAsNumber, shape = form.elements[side + '_shape'].value
      if (!input.checkValidity() || !Number.isInteger(length)) { input.reportValidity(); return }
      if (!Object.hasOwn(fadeShapes, shape)) return
      const saved = clip['fade_' + side]
      if (length !== (saved?.length ?? 0) || length > 0 && shape !== saved?.shape) {
        changes.push({op: 'fade_clip', id, side, length, shape})
      }
    }
  } else {
    const change = {op: fields.op, id}
    for (const key of fields.keys) {
      const input = form.elements[key]
      if (!input.checkValidity() || !Number.isFinite(input.valueAsNumber)) { input.reportValidity(); return }
      change[key] = input.valueAsNumber
    }
    if (action === 'trim' && change.end <= change.start) { say('The trim end must be after its start'); return }
    changes.push(change)
  }
  const key = id + ':' + action
  const prior = audioDrafts.get(key)
  audioDrafts.delete(key)
  if (!changes.length) { panels(); return }
  if (!await apply(changes, revision) && prior) {
    if (!audioDrafts.has(key)) audioDrafts.set(key, prior)
    panels()
  }
}

const photoBrushFields = {
  size: ['Size', 20, .5, 5000, 'px'],
  hardness: ['Hardness', 100, 0, 100, '%'],
  opacity: ['Opacity', 100, 0, 100, '%'],
  flow: ['Flow', 100, 0, 100, '%'],
  spacing: ['Spacing', 10, 0, 1000, '%'],
}
const photoBrush = {
  ...Object.fromEntries(Object.entries(photoBrushFields).map(([key, [, value]]) => [key, value])),
  color: '#000000', pressure: 'none',
}
const photoBrushTools = ['brush', 'eraser', 'clone', 'heal', 'repair']
const isPhotoBrush = () => mode === 'photo' && photoBrushTools.includes(tool)
const photoBrushMaxPoints = 8192
const photoBrushSources = new Map()
let photoBrushCursor
const retouchSources = {clone: {choice: '', aligned: true}, heal: {choice: '', aligned: true}}
const activeRetouchSource = () => mode === 'photo' && Object.hasOwn(retouchSources, tool) ? retouchSources[tool] : null
const retouchAction = () => tool === 'heal' ? 'heal' : 'clone'

function resetRetouchSource(state) {
  state.anchor = state.offset = state.keyboardPoint = null
  state.sampling = false
}

function resetRetouchSources() {
  for (const state of Object.values(retouchSources)) resetRetouchSource(state)
}

function retouchSourceLayer(state, destination) {
  return state.choice ? layers.get(state.choice) : destination
}

function setRetouchStatus(message) {
  const status = $('#clone-status')
  if (status.textContent !== message) status.textContent = message
}

function syncRetouchSource(layer) {
  const state = activeRetouchSource()
  const repairing = mode === 'photo' && tool === 'repair'
  const maskPainting = editsPhotoMask(doc && displayedLayer())
  const set = $('#clone-set-source')
  $('#clone-settings').hidden = !state
  $('#clone-tools').hidden = !state && !repairing && !maskPainting
  set.hidden = !state
  $('#photo-mask-pixels').hidden = !maskPainting
  if (!state) {
    if (maskPainting) setRetouchStatus(!layer ? 'Mask selected · Unlock and show the image to edit.'
      : layer.raster.mask.enabled ? 'Editing mask · White reveals, black hides.' : 'Editing mask · Mask disabled.')
    else if (repairing) setRetouchStatus(layer ? 'Spot repair · Paint over a blemish.' : 'Select an unlocked, visible image layer.')
    return
  }
  const sourceList = $('#clone-source-layer')
  const images = doc.layers.filter(item => item.kind === 'raster')
  if (state.choice === layer?.id || !images.some(item => item.id === state.choice)) state.choice = ''
  const options = [['', 'Current layer'], ...images.filter(item => item.id !== layer?.id).map(item => [item.id, title(item)])]
  if (sourceList.options.length !== options.length || options.some(([id, name], index) =>
    sourceList.options[index].value !== id || sourceList.options[index].text !== name)) {
    sourceList.replaceChildren(...options.map(([id, label]) => new Option(label, id)))
  }
  sourceList.value = state.choice
  $('#clone-aligned').checked = state.aligned
  const source = retouchSourceLayer(state, layer)
  const anchor = state.anchor
  if (anchor && (anchor.destination !== layer?.id || anchor.source !== source?.id ||
    !pointInBrushImage(anchor.point, source)) || !layer) resetRetouchSource(state)
  set.disabled = !layer
  set.setAttribute('aria-pressed', String(Boolean(state.sampling)))
  set.textContent = state.sampling ? 'Cancel sampling' : 'Set source'
  $('#stage').setAttribute('aria-describedby', state.sampling ? 'clone-keyboard-help' : 'brush-keyboard-help')
  const prompt = tool === 'heal' ? 'Heal · Alt-click or set a source.' : 'Alt-click or set a source.'
  setRetouchStatus(state.sampling ? 'Choose a point on the source layer.'
    : state.anchor ? `Source set. Paint to ${retouchAction()}.` : prompt)
}

function toggleRetouchSampling() {
  const state = activeRetouchSource(), layer = brushTarget()
  if (!state || !layer || drag || busy) return
  state.sampling = !state.sampling
  const {width, height} = retouchSourceLayer(state, layer).raster
  state.keyboardPoint = state.sampling ? [Math.floor(width / 2) + .5, Math.floor(height / 2) + .5] : null
  syncRetouchSource(layer)
  if (state.sampling) $('#stage').focus({preventScroll: true})
  showPhotoBrushCursor()
}

function setRetouchAnchor(state, layer, source, point) {
  if (!pointInBrushImage(point, source)) { say('Choose a point inside the source image.'); return }
  resetRetouchSource(state)
  state.anchor = {destination: layer.id, source: source.id, point: point.slice(0, 2)}
  syncRetouchSource(layer)
  showPhotoBrushCursor()
}

function showRetouchMarker(overlay, destination) {
  const state = activeRetouchSource()
  if (!state || !destination) return
  const source = retouchSourceLayer(state, destination)
  const matrix = source && sourceToWorld(source)
  if (!matrix || !matrixValues(matrix).every(Number.isFinite)) return
  const stroke = drag?.brush
  const offset = stroke?.retouch?.offset || state.offset
  const cursor = photoBrushCursor?.id === destination.id && photoBrushCursor.point
  const point = state.sampling ? state.keyboardPoint : cursor && offset && (stroke || state.aligned)
    ? [cursor[0] + offset[0], cursor[1] + offset[1]] : state.anchor?.point
  if (!pointInBrushImage(point, source)) return
  const {x, y} = matrix.transformPoint({x: point[0], y: point[1]})
  const px = 6 * activeBoard().width / Math.max(1, $('#sheet').getBoundingClientRect().width)
  const path = `M${x - px} ${y}h${2 * px}M${x} ${y - px}v${2 * px}`
  for (const kind of ['edge', 'line']) {
    overlay.append(svgEl('path', {d: path, class: 'clone-marker-' + kind, fill: 'none',
      'vector-effect': 'non-scaling-stroke', 'data-clone-marker': ''}))
  }
}

function retouchStrokeSource(state, layer, firstPoint) {
  const anchor = state.anchor
  if (!anchor) {
    setRetouchStatus('Set a source before painting.')
    return null
  }
  const source = retouchSourceLayer(state, layer)
  if (!source || anchor.destination !== layer.id || anchor.source !== source.id) return null
  const [x, y] = anchor.point
  const offset = state.aligned && state.offset ? state.offset : [x - firstPoint[0], y - firstPoint[1]]
  const sampleShift = offset.map(value => Math.sign(value) * Math.round(Math.abs(value)))
  return {state, anchor, source, offset, sampleShift}
}

let pendingPhotoStroke

function photoStrokeSnapshot(layer) {
  const {asset, width, height} = layer.raster
  return {id: layer.id, name: title(layer), asset, width, height, mask: layer.raster.mask}
}

function photoStrokeLabel(payload) {
  if (payload.op === 'paint') return payload.mode === 'erase' ? 'Eraser' : 'Brush'
  return {heal: 'Heal', clone: 'Clone', repair: 'Spot repair'}[payload.op]
}

function retainRetouchAlignment(retouch) {
  if (retouch?.state.aligned && retouch.state.anchor === retouch.anchor) {
    retouch.state.offset = retouch.offset
    showPhotoBrushCursor()
  }
}

async function commitPhotoStroke(payload, revision, retouch, layer) {
  if (pendingPhotoStroke) return
  const candidate = {payload, revision, retouch, target: photoStrokeSnapshot(layer),
    source: retouch ? photoStrokeSnapshot(retouch.source) : null}
  let conflict = false
  if (await apply([payload], revision, message => {
    conflict = /^revision conflict\b/i.test(message)
    if (!conflict) say(message)
  })) {
    retainRetouchAlignment(retouch)
  } else if (conflict) {
    pendingPhotoStroke = candidate
    candidate.reviewed = doc.revision > revision ? doc.revision : null
    $('#brush-options').hidePopover()
    const dialog = $('#photo-stroke-review')
    syncPhotoStrokeReview()
    dialog.showModal()
    $('#photo-stroke-review-heading').focus({preventScroll: true})
  }
}

function photoStrokeReviewDialog() {
  return `<dialog id="photo-stroke-review" aria-labelledby="photo-stroke-review-heading" aria-describedby="photo-stroke-review-description">
    <h2 id="photo-stroke-review-heading" tabindex="-1">Review unsaved stroke</h2>
    <div class="photo-stroke-review-body" role="region" aria-label="Stroke comparison" tabindex="0">
      <p id="photo-stroke-review-description">The project changed before this stroke could be saved. Compare it with the saved target before applying.</p>
      <p id="photo-stroke-review-status" role="status" hidden></p>
      <dl>
        <div><dt>Brush</dt><dd id="photo-stroke-review-tool"></dd></div>
        <div><dt>Target</dt><dd id="photo-stroke-review-target"></dd></div>
        <div id="photo-stroke-review-source-row" hidden><dt>Sample</dt><dd id="photo-stroke-review-source"></dd></div>
      </dl>
      <p id="photo-stroke-review-changes" role="status"></p>
      <figure id="photo-stroke-review-preview" hidden>
        <svg id="photo-stroke-review-thumbnail" role="img" aria-label="Saved target with pending stroke footprint"></svg>
        <figcaption id="photo-stroke-review-caption">Saved target · shaded stroke area</figcaption>
      </figure>
    </div>
    <div class="photo-stroke-review-actions">
      <button type="button" id="photo-stroke-discard">Discard stroke</button>
      <button type="button" id="photo-stroke-refresh" hidden>Review latest</button>
      <button type="button" class="cta" id="photo-stroke-apply">Apply stroke</button>
    </div>
  </dialog>`
}

function photoStrokeRetryProblem(candidate) {
  const target = layers.get(candidate.target.id)
  if (target?.kind !== 'raster') return 'The original target image is missing.'
  if (target.raster.sequence) return 'The target is now an image sequence.'
  if (candidate.payload.target === 'mask' && !target.raster.mask) return 'The target layer mask is missing.'
  if (lockedNodes.has(target.id)) return 'The target or its group is locked.'
  let visible = target.visible
  for (let parent = parents.get(target.id); parent; parent = parents.get(parent)) {
    if (groups.get(parent)?.visible === false) visible = false
  }
  if (!visible) return 'The target or its group is hidden.'
  if (candidate.target.width !== target.raster.width || candidate.target.height !== target.raster.height) {
    return 'The target’s source pixel dimensions changed.'
  }
  if (candidate.source) {
    const source = layers.get(candidate.source.id)
    if (source?.kind !== 'raster' || !pngAssetPath(source.raster.asset)) return 'The original sample image is missing.'
    if (source.raster.sequence || candidate.source.width !== source.raster.width
      || candidate.source.height !== source.raster.height) return 'The original sample’s image type or pixel dimensions changed.'
  }
  return ''
}

function syncPhotoStrokeReview() {
  const candidate = pendingPhotoStroke
  if (!candidate) return
  const {payload, target, source, reviewed, working, error} = candidate
  const fresh = reviewed === doc.revision
  const thumbnail = $('#photo-stroke-review-thumbnail')
  const current = layers.get(target.id)
  const maskStroke = payload.target === 'mask'
  const currentMask = current?.raster?.mask
  const currentAsset = maskStroke ? currentMask?.asset : current?.raster?.asset
  const targetCompatible = current?.raster?.width === target.width && current?.raster?.height === target.height && !current.raster.sequence
  const canShow = fresh && targetCompatible && pngAssetPath(currentAsset)
  const previewKey = canShow ? currentAsset : ''
  const targetName = current ? title(current) : target.name
  const currentSample = source && layers.get(source.id)
  $('#photo-stroke-review-tool').textContent = photoStrokeLabel(payload) + (maskStroke ? ' · Layer mask' : '')
  $('#photo-stroke-review-target').textContent = targetName === target.id ? target.id : `${targetName} (${target.id})`
  $('#photo-stroke-review-source-row').hidden = !source
  if (source) {
    const sourceName = currentSample ? title(currentSample) : source.name
    $('#photo-stroke-review-source').textContent = sourceName === source.id ? source.id : `${sourceName} (${source.id})`
  }
  const comparison = fresh ? [
    `Revision ${candidate.revision} → ${reviewed}.`,
    currentAsset ? `${maskStroke ? 'Mask' : 'Target'} pixels ${currentAsset === (maskStroke ? target.mask?.asset : target.asset) ? 'unchanged' : 'changed'}.` : '',
    maskStroke && currentMask && (currentMask.enabled !== target.mask?.enabled || currentMask.density !== target.mask?.density)
      ? 'Mask settings changed.' : '',
    currentMask && photoMaskFeather(currentMask) !== photoMaskFeather(target.mask)
      ? `Mask feather changed from ${photoMaskFeather(target.mask)} to ${photoMaskFeather(currentMask)} px.` : '',
    currentSample?.raster?.asset ? `Sample pixels ${currentSample.raster.asset === source.asset ? 'unchanged' : 'changed'}.` : '',
  ].filter(Boolean).join(' ') : reviewed == null ? '' : 'The saved revision changed again. Review the latest version before applying.'
  $('#photo-stroke-review-changes').textContent = comparison
  $('#photo-stroke-review-preview').hidden = !canShow
  $('#photo-stroke-review-caption').textContent = maskStroke ? 'Saved mask · shaded stroke area' : 'Saved target · shaded stroke area'
  thumbnail.setAttribute('aria-label', maskStroke ? 'Saved mask with pending stroke footprint' : 'Saved target with pending stroke footprint')
  if (thumbnail.dataset.asset !== previewKey) {
    thumbnail.dataset.asset = previewKey
    thumbnail.replaceChildren()
    if (canShow) {
      const {width, height} = current.raster
      thumbnail.setAttribute('viewBox', `0 0 ${width} ${height}`)
      const image = svgEl('image', {width, height, href: pngAssetPath(currentAsset)})
      thumbnail.append(image, photoStrokeFootprint(payload, width, height))
    }
  }
  const problem = fresh ? photoStrokeRetryProblem(candidate) : ''
  const status = $('#photo-stroke-review-status')
  status.textContent = working || error || problem || (!fresh && reviewed == null ? 'Load the latest saved revision to review this stroke.' : '')
  status.hidden = !status.textContent
  $('#photo-stroke-discard').disabled = Boolean(working)
  $('#photo-stroke-refresh').hidden = fresh
  $('#photo-stroke-refresh').disabled = Boolean(working)
  $('#photo-stroke-apply').disabled = !fresh || Boolean(working || problem || error)
}

function focusPhotoStrokeReview() {
  $('.photo-stroke-review-body').scrollTop = 0
  $('#photo-stroke-review-heading').focus({preventScroll: true})
}

async function refreshPhotoStrokeReview() {
  const candidate = pendingPhotoStroke
  if (!candidate || candidate.working || busy) return
  candidate.error = ''
  candidate.working = 'Loading latest revision…'
  syncPhotoStrokeReview()
  try {
    await reloadState()
    if (doc.revision <= candidate.revision) throw new Error('The latest saved revision is unavailable. Try again.')
    candidate.reviewed = doc.revision
  } catch (error) {
    candidate.error = error.message || 'Could not load the saved revision. Try again.'
  } finally {
    candidate.working = ''
    syncPhotoStrokeReview()
    focusPhotoStrokeReview()
  }
}

async function applyReviewedPhotoStroke() {
  const candidate = pendingPhotoStroke
  if (!candidate || candidate.working || candidate.error || busy || doc.revision !== candidate.reviewed
      || photoStrokeRetryProblem(candidate)) return
  candidate.working = 'Applying stroke…'
  syncPhotoStrokeReview()
  let failure = ''
  const saved = await apply([candidate.payload], candidate.reviewed, message => { failure = message })
  candidate.working = ''
  if (saved) {
    retainRetouchAlignment(candidate.retouch)
    $('#photo-stroke-review').close()
    return
  }
  // Keep the exact candidate and require a fresh review after any failed retry.
  candidate.reviewed = null
  candidate.error = failure || 'The stroke could not be applied. Review the latest saved version to try again.'
  syncPhotoStrokeReview()
  focusPhotoStrokeReview()
}

function setupPhotoStrokeReview() {
  const dialog = $('#photo-stroke-review')
  $('#photo-stroke-discard').addEventListener('click', () => dialog.close())
  $('#photo-stroke-refresh').addEventListener('click', refreshPhotoStrokeReview)
  $('#photo-stroke-apply').addEventListener('click', applyReviewedPhotoStroke)
  dialog.addEventListener('cancel', event => { if (pendingPhotoStroke?.working) event.preventDefault() })
  dialog.addEventListener('close', () => {
    pendingPhotoStroke = null
    $('#photo-stroke-review-thumbnail').removeAttribute('data-asset')
    $('#photo-stroke-review-thumbnail').replaceChildren()
    $('#stage').focus({preventScroll: true})
  })
}

function photoBrushSettings() {
  return `<section id="brush-options" popover role="dialog" aria-labelledby="brush-heading">
    <h2 id="brush-heading">Brush settings</h2>
    <p id="retouch-purpose" class="muted" hidden></p>
    <div id="mask-color-presets" role="group" aria-label="Mask brush color" hidden>
      <button type="button" id="mask-paint-hide">Black · Hide</button>
      <button type="button" id="mask-paint-reveal">White · Reveal</button>
    </div>
    <div class="brush-settings-grid">
      <label id="brush-color-field" for="brush-color">Color</label>
      <input id="brush-color" aria-label="Brush color" type="color" value="${photoBrush.color}">
      ${Object.entries(photoBrushFields).map(([key, [label, value, min, max, unit]]) => `
        <label for="brush-${key}">${label}</label><div class="brush-number">
          <input id="brush-${key}" aria-label="${label} (${unit === '%' ? 'percent' : 'source pixels'})"
            type="number" inputmode="decimal" value="${value}" min="${min}" max="${max}" step="any"><span>${unit}</span>
        </div>`).join('')}
      <label for="brush-pressure">Pen pressure</label>
      <select id="brush-pressure"><option value="none">None</option><option value="size">Size</option>
        <option value="opacity">Opacity</option><option value="both">Size &amp; opacity</option></select>
    </div>
    <fieldset id="clone-settings" class="brush-settings-grid" hidden>
      <label for="clone-source-layer">Source layer</label><select id="clone-source-layer"></select>
      <label for="clone-aligned">Keep source aligned</label><input type="checkbox" id="clone-aligned" checked>
    </fieldset>
    <p class="muted">Size is measured in source pixels. Spacing is a percentage of brush size.</p>
    <p id="brush-problem" role="status" hidden></p>
  </section>`
}

function brushTarget() {
  const layer = displayedLayer()
  if (layer?.kind !== 'raster' || layer.raster.sequence || grouping || lockedNodes.has(layer.id) || !layer.visible) return null
  for (let parent = parents.get(layer.id); parent; parent = parents.get(parent)) {
    if (groups.get(parent)?.visible === false) return null
  }
  return layer
}

function brushSettingsProblem() {
  for (const [field, [label,, min, max, unit]] of Object.entries(photoBrushFields)) {
    if (!Number.isFinite(photoBrush[field]) || photoBrush[field] < min || photoBrush[field] > max) {
      return `Enter ${label.toLowerCase()} from ${min} to ${max}${unit === '%' ? '%' : ' px'}.`
    }
  }
  return ''
}

function editsPhotoMask(layer) {
  return mode === 'photo' && ['brush', 'eraser'].includes(tool) && Boolean(layer?.raster?.mask) && photoMaskTarget === layer.id
}

function brushPayload(layer, points, retouch) {
  const settings = {id: layer.id, points, size: photoBrush.size, hardness: photoBrush.hardness / 100,
    opacity: photoBrush.opacity / 100, flow: photoBrush.flow / 100, spacing: photoBrush.spacing / 100,
    pressure: photoBrush.pressure}
  if (tool === 'repair') return {op: 'repair', ...settings}
  const mask = editsPhotoMask(layer)
  const target = mask ? {target: 'mask'} : {}
  return retouch
    ? {op: retouchAction(), ...settings, offset: retouch.offset, ...(retouch.source.id === layer.id ? {} : {source_layer: retouch.source.id})}
    : {op: 'paint', ...settings, ...target, color: mask ? photoMaskBrushColor : photoBrush.color, mode: tool === 'eraser' ? 'erase' : 'normal'}
}

function sourceToWorld(layer) {
  return worldMatrices.get(layer.id)?.translate(layer.x, layer.y)
    .scale(layer.width / layer.raster.width, layer.height / layer.raster.height)
}

function photoBrushInverse(layer) {
  const viewMatrix = $('#art').getScreenCTM(), source = sourceToWorld(layer)
  if (!viewMatrix || !source) return null
  const inverse = DOMMatrix.fromMatrix(viewMatrix).multiply(source).inverse()
  return matrixValues(inverse).every(Number.isFinite) ? inverse : null
}

function brushSourcePoint(event, inverse, pressureOverride) {
  const {x, y} = inverse.transformPoint({x: event.clientX, y: event.clientY})
  const pressure = pressureOverride ?? (event.pointerType === 'pen' ? Math.min(1, Math.max(0, event.pressure)) : 1)
  return Number.isFinite(x) && Number.isFinite(y) && Number.isFinite(pressure) ? [x, y, pressure] : null
}

function pointInBrushImage(point, layer) {
  return point && point[0] >= 0 && point[0] < layer.raster.width && point[1] >= 0 && point[1] < layer.raster.height
}

function smallBrushCanvas(layer) {
  const canvas = document.createElement('canvas')
  const {width, height} = layer.raster
  const ratio = Math.min(1, 512 / Math.max(width, height))
  canvas.width = Math.max(1, Math.round(width * ratio))
  canvas.height = Math.max(1, Math.round(height * ratio))
  return canvas
}

function prepareBrushSource(layer, asset = layer.raster.asset) {
  if (!photoBrushSources.has(asset)) {
    const source = {asset}
    source.promise = (async () => {
      const href = pngAssetPath(asset)
      if (!href) throw new Error('Invalid image asset')
      const response = await fetch(href)
      if (!response.ok) throw new Error('Image preview unavailable')
      const bitmap = await createImageBitmap(await response.blob())
      try {
        const canvas = smallBrushCanvas(layer)
        canvas.getContext('2d').drawImage(bitmap, 0, 0, canvas.width, canvas.height)
        return canvas
      } finally { bitmap.close() }
    })()
    source.promise.catch(() => { if (photoBrushSources.get(asset) === source) photoBrushSources.delete(asset) })
    if (photoBrushSources.size >= 3) photoBrushSources.delete(photoBrushSources.keys().next().value)
    photoBrushSources.set(asset, source)
  }
  return photoBrushSources.get(asset).promise
}

function brushPressureFactors(settings, value) {
  const sizing = settings.pressure === 'size' || settings.pressure === 'both'
  const strength = settings.pressure === 'opacity' || settings.pressure === 'both'
  return [sizing ? value : 1, strength ? value : 1]
}

function photoStrokeFootprint(payload, width, height) {
  const image = svgEl('svg', {width, height, overflow: 'hidden', 'data-stroke-footprint': ''})
  if (!payload.opacity || !payload.flow) return image
  const stride = Math.ceil(payload.points.length / 256)
  const points = payload.points.filter((_, index) => index % stride === 0 || index === payload.points.length - 1)
  const radius = p => payload.size * brushPressureFactors(payload, p[2])[0] / 2
  if (payload.pressure === 'size' || payload.pressure === 'both') {
    const footprint = []
    for (let index = 1; index < points.length; index++) {
      const [x, y] = points[index - 1], [nextX, nextY] = points[index]
      const length = Math.hypot(nextX - x, nextY - y)
      if (!length) continue
      const nx = (nextY - y) / length, ny = (x - nextX) / length
      const a = radius(points[index - 1]), b = radius(points[index])
      footprint.push(`M${x + nx * a} ${y + ny * a} L${nextX + nx * b} ${nextY + ny * b}
        L${nextX - nx * b} ${nextY - ny * b} L${x - nx * a} ${y - ny * a} Z`)
    }
    for (const point of points) {
      const r = radius(point)
      if (r > 0) footprint.push(`M${point[0] - r} ${point[1]} a${r} ${r} 0 0 1 ${2 * r} 0 a${r} ${r} 0 0 1 ${-2 * r} 0 Z`)
    }
    image.append(svgEl('path', {d: footprint.join(' ')}))
  } else if (points.length === 1) {
    image.append(svgEl('circle', {cx: points[0][0], cy: points[0][1], r: payload.size / 2}))
  } else {
    image.append(svgEl('polyline', {points: points.map(([x, y]) => `${x},${y}`).join(' '),
      fill: 'none', stroke: 'currentColor', 'stroke-width': payload.size, 'stroke-linecap': 'round', 'stroke-linejoin': 'round'}))
  }
  return image
}

function showSpotFootprint(overlay, matrix, stroke) {
  const {width, height} = stroke.layer.raster
  const transform = svgEl('g', {transform: svgMatrix(matrixValues(matrix)), 'data-spot-footprint': ''})
  transform.append(photoStrokeFootprint(stroke.payload, width, height))
  overlay.append(transform)
}

function showPhotoBrushCursor() {
  const overlay = $('#brush-overlay')
  if (!overlay) return
  overlay.replaceChildren()
  const layer = isPhotoBrush() && brushTarget()
  const cursor = photoBrushCursor
  if (!layer) return
  const board = activeBoard(), matrix = sourceToWorld(layer)
  if (!matrix || !matrixValues(matrix).every(Number.isFinite)) return
  overlay.setAttribute('viewBox', `${board.x} ${board.y} ${board.width} ${board.height}`)
  showRetouchMarker(overlay, layer)
  const stroke = drag?.brush
  if (stroke?.payload.op === 'repair' && stroke.layer.id === layer.id) showSpotFootprint(overlay, matrix, stroke)
  if (activeRetouchSource()?.sampling || cursor?.id !== layer.id || !pointInBrushImage(cursor.point, layer) || brushSettingsProblem()) return
  const [x, y, value] = cursor.point
  const [diameter] = brushPressureFactors(photoBrush, value)
  const group = svgEl('g', {transform: svgMatrix(matrixValues(matrix))})
  const attributes = {cx: x, cy: y, r: photoBrush.size * diameter / 2, fill: 'none', 'vector-effect': 'non-scaling-stroke'}
  group.append(svgEl('circle', {...attributes, class: 'brush-cursor-edge'}), svgEl('circle', {...attributes, class: 'brush-cursor-line'}))
  overlay.append(group)
}

function updatePhotoBrushUI() {
  const painting = isPhotoBrush(), layer = painting && brushTarget(), stage = $('#stage')
  const retouch = activeRetouchSource(), repairing = mode === 'photo' && tool === 'repair'
  const maskPainting = editsPhotoMask(doc && displayedLayer())
  stage.toggleAttribute('data-brush', Boolean(layer))
  if (painting) {
    stage.tabIndex = 0
    stage.setAttribute('aria-label', repairing ? 'Photo spot repair canvas' : retouch ? `Photo ${retouchAction()} canvas` : maskPainting ? 'Photo layer mask canvas' : 'Photo brush canvas')
    stage.setAttribute('aria-describedby', 'brush-keyboard-help')
  } else {
    stage.removeAttribute('tabindex')
    stage.removeAttribute('aria-label')
    stage.removeAttribute('aria-describedby')
  }
  $('#brush-color-field').hidden = $('#brush-color').hidden = tool === 'eraser' || Boolean(retouch) || repairing
  $('#brush-color').setAttribute('aria-label', maskPainting ? 'Mask brush color' : 'Brush color')
  $('#brush-color').value = maskPainting ? photoMaskBrushColor : photoBrush.color
  $('#mask-color-presets').hidden = !maskPainting || tool === 'eraser'
  $('#brush-heading').textContent = maskPainting ? 'Mask brush settings' : repairing ? 'Spot repair settings' : tool === 'heal' ? 'Heal settings' : tool === 'clone' ? 'Clone settings' : 'Brush settings'
  const purpose = $('#retouch-purpose')
  purpose.hidden = !retouch && !repairing && !maskPainting
  purpose.textContent = maskPainting ? 'White reveals, black hides and grays partially reveal. Eraser reveals.' : repairing ? 'Click or drag over the blemish. Spot repair uses nearby texture and edges. The result appears after the stroke.' : tool === 'heal' ? 'Use sampled texture to repair a blemish while blending with nearby color and tone. The result appears after the stroke.'
    : 'Copy pixels directly from the sampled area.'
  syncRetouchSource(layer)
  const sequence = doc && mode === 'photo' && displayedLayer()?.raster?.sequence
  if (mode === 'photo') {
    for (const key of photoBrushTools) {
      const control = $(`[data-action="tool:${key}"]`)
      if (control) {
        control.disabled = Boolean(sequence)
        control.setAttribute('aria-pressed', String(tool === key))
      }
    }
  }
  const problem = painting ? (sequence ? 'Image sequences are read-only for pixel edits. Select a still image to paint.' :
    brushSettingsProblem() || (!layer ? 'Select an unlocked, visible image layer to paint.' : '')) : ''
  $('#brush-problem').textContent = problem
  $('#brush-problem').hidden = !problem
  if (layer && tool !== 'heal' && !repairing) {
    prepareBrushSource(layer).catch(() => {})
    if (maskPainting && layer.raster.mask.enabled) {
      const mask = layer.raster.mask
      prepareBrushSource(layer, mask.asset).catch(() => {})
      if (photoMaskFeather(mask)) prepareBrushSource(layer, photoMaskPreviewAsset(mask)).catch(() => {})
    }
    const source = retouch && retouchSourceLayer(retouch, layer)
    if (source && source.id !== layer.id) prepareBrushSource(source).catch(() => {})
  }
  showPhotoBrushCursor()
}

function setupPhotoBrush() {
  setupPhotoStrokeReview()
  setupPhotoMask()
  for (const [id, color] of [['mask-paint-hide', '#000000'], ['mask-paint-reveal', '#ffffff']]) {
    $('#' + id).addEventListener('click', () => {
      photoMaskBrushColor = color
      updatePhotoBrushUI()
    })
  }
  for (const key of [...Object.keys(photoBrushFields), 'pressure', 'color']) {
    $('#brush-' + key).addEventListener('input', event => {
      if (key === 'color' && editsPhotoMask(displayedLayer())) photoMaskBrushColor = event.target.value
      else photoBrush[key] = key === 'pressure' || key === 'color' ? event.target.value : event.target.valueAsNumber
      updatePhotoBrushUI()
    })
  }
  $('#clone-source-layer').addEventListener('change', event => {
    const state = activeRetouchSource()
    if (!state) return
    state.choice = event.target.value
    resetRetouchSource(state)
    updatePhotoBrushUI()
  })
  $('#clone-aligned').addEventListener('change', event => {
    const state = activeRetouchSource()
    if (!state) return
    state.aligned = event.target.checked
    state.offset = null
    showPhotoBrushCursor()
  })
  $('#stage').addEventListener('pointerleave', () => {
    if (!drag?.brush) { photoBrushCursor = null; showPhotoBrushCursor() }
  })
}

const photoBrushProfiles = [
  [.007, .653], [.180, .551], [.344, .463], [.493, .375], [.632, .286],
  [.722, .224], [.811, .168], [.878, .118], [1, 0],
]

const photoBrushCoverage = [.434, .512, .615, .710, .819, .949, .949, .949, .949]

function brushPreviewKernel(dabRadius, hardness, x, y) {
  const radius = Math.max(.65, dabRadius)
  let peak = (dabRadius / radius) ** 2
  const index = Math.min(7, Math.floor(hardness * 8)), t = hardness * 8 - index
  const [a, b] = photoBrushProfiles[index], [c, d] = photoBrushProfiles[index + 1]
  const coverage = photoBrushCoverage[index] + (photoBrushCoverage[index + 1] - photoBrushCoverage[index]) * t
  const minimum = Math.min(radius * .19 + .43, 1.18, radius * .62)
  const tiny = Math.max(0, 4 - radius) * Math.min(radius, 1) * Math.max(0, 1 - 1.6 * hardness)
  let core = Math.min((a + (c - a) * t) * radius - .075 * tiny, radius - minimum)
  const sigma = Math.max((b + (d - b) * t) * radius + .065 * tiny, minimum)
  const unit = value => Math.max(0, Math.min(1, value))
  const correction = unit((4 - radius) * 2) * unit((.625 - hardness) * 32)
  if (correction > 0) {
    const target = coverage * radius ** 2
    const extra = Math.max(0, target - sigma ** 2)
    const linear = Math.sqrt(Math.PI) * sigma
    const correctedCore = (2 * extra) / (Math.hypot(linear, 2 * Math.sqrt(extra)) + linear)
    core += (correctedCore - core) * correction
    peak *= 1 + (Math.min(1, target / sigma ** 2) - 1) * correction
  }
  const reach = core + 3.1 * sigma
  const alpha = distance => {
    const feather = (distance - core) / sigma
    return feather >= 3.1 ? 0 : Math.min(1, peak * Math.exp(-(Math.max(0, feather) ** 2)))
  }
  const stabilize = unit((1.5 - dabRadius) * 2)
  let work = 0
  if (stabilize > 0 && peak > 0) {
    const fx = x - Math.floor(x), fy = y - Math.floor(y), extent = Math.ceil(reach) + 1
    let area = 0
    for (let row = -extent; row <= extent; row++) {
      for (let column = -extent; column <= extent; column++) {
        area += alpha(Math.hypot(column + .5 - fx, row + .5 - fy))
      }
    }
    work = (2 * extent + 1) ** 2
    if (area > 0) peak *= 1 + (Math.PI * dabRadius ** 2 * coverage / area - 1) * stabilize
  }
  return {alpha, reach, work}
}

function brushPreviewDab(stroke, x, y, pressure) {
  const {payload, mask, coverage} = stroke
  const [diameter, peak] = brushPressureFactors(payload, pressure)
  const dabRadius = payload.size * diameter / 2
  if (dabRadius <= 0 || peak <= 0 || !payload.flow || !payload.opacity) return 0
  const kernel = brushPreviewKernel(dabRadius, payload.hardness, x, y)
  const {reach} = kernel
  const dx = stroke.layer.raster.width / mask.width, dy = stroke.layer.raster.height / mask.height
  const left = Math.max(0, Math.floor((x - reach) / dx)), right = Math.min(mask.width, Math.ceil((x + reach) / dx))
  const top = Math.max(0, Math.floor((y - reach) / dy)), bottom = Math.min(mask.height, Math.ceil((y + reach) / dy))
  if (right <= left || bottom <= top) return kernel.work
  const image = stroke.maskImage.data
  const [red, green, blue] = stroke.color
  for (let row = top; row < bottom; row++) {
    const dy2 = ((row + .5) * dy - y) ** 2
    for (let col = left; col < right; col++) {
      const at = row * mask.width + col, prior = coverage[at]
      if (peak <= prior) continue
      const distance = Math.sqrt(((col + .5) * dx - x) ** 2 + dy2)
      const strength = payload.flow * kernel.alpha(distance)
      if (!strength) continue
      const amount = prior + (peak - prior) * strength
      coverage[at] = amount
      const pixel = at * 4
      if (stroke.sampled) {
        const {width, height, data} = stroke.sampled
        const source = stroke.retouch.source.raster
        const [ox, oy] = stroke.retouch.sampleShift
        const sx = Math.floor((col + .5) * dx) + ox, sy = Math.floor((row + .5) * dy) + oy
        if (sx < 0 || sy < 0 || sx >= source.width || sy >= source.height) continue
        const sample = 4 * (Math.floor(sy * height / source.height) * width + Math.floor(sx * width / source.width))
        image[pixel] = data[sample]
        image[pixel + 1] = data[sample + 1]
        image[pixel + 2] = data[sample + 2]
        image[pixel + 3] = Math.round(amount * data[sample + 3])
      } else {
        image[pixel] = red
        image[pixel + 1] = green
        image[pixel + 2] = blue
        image[pixel + 3] = Math.round(amount * 255)
      }
    }
  }
  stroke.dirty = stroke.dirty
    ? [Math.min(stroke.dirty[0], left), Math.min(stroke.dirty[1], top),
      Math.max(stroke.dirty[2], right), Math.max(stroke.dirty[3], bottom)]
    : [left, top, right, bottom]
  return kernel.work + (right - left) * (bottom - top)
}

function brushFeatherPass(source, target, lines, length, stride, nextLine, radius, blend) {
  const narrow = (1 - blend) / (2 * radius + 1), wide = blend / (2 * radius + 3)
  for (let line = 0; line < lines; line++) {
    const start = line * nextLine, last = length - 1
    const at = position => source[start + stride * Math.max(0, Math.min(last, position))]
    let sum = source[start] * (radius + 1)
    for (let i = 1; i <= Math.min(radius, last); i++) sum += source[start + i * stride]
    sum += Math.max(0, radius - last) * source[start + last * stride]
    for (let i = 0; i < length; i++) {
      const left = at(i - radius - 1), right = at(i + radius + 1)
      target[start + i * stride] = sum * narrow + (sum + left + right) * wide
      sum += right - at(i - radius)
    }
  }
}

function brushFeatherDelta(feather, width, height) {
  let source = feather.change, target = feather.scratch
  const radius = Math.floor((Math.sqrt(4 * feather.sigma ** 2 + 1) - 1) / 2)
  const blend = Math.max(0, Math.min(1, (feather.sigma ** 2 - radius * (radius + 1)) / (2 * (radius + 1))))
  for (let pass = 0; pass < 6; pass++) {
    const horizontal = pass % 2 === 0
    brushFeatherPass(source, target, horizontal ? height : width, horizontal ? width : height,
      horizontal ? 1 : width, horizontal ? width : 1, radius, blend)
    source = target
    target = target === feather.scratch ? feather.filtered : feather.scratch
  }
  return source
}

function composeMaskPreview(stroke, [left, top, right, bottom]) {
  const {visibility, originalMask, strength, gray, density, feather} = stroke.layerMask
  const {coverage, output, base, payload} = stroke
  const {width} = strength
  for (let y = top; y < bottom; y++) {
    for (let x = left; x < right; x++) {
      const index = y * width + x, at = 4 * index
      const alpha = originalMask.data[at + 3]
      const repaired = alpha + (gray - alpha) * coverage[index] * payload.opacity
      if (feather) {
        feather.change[index] = repaired - alpha
      } else strength.data[at + 3] = 255 - (255 - repaired) * density
    }
  }
  if (feather) {
    // Blur only the change made by this stroke. The saved feathered mask supplies the baseline.
    const blurred = brushFeatherDelta(feather, width, strength.height)
    for (let i = 0; i < blurred.length; i++) {
      const at = i * 4 + 3
      const corrected = Math.max(0, Math.min(255, feather.saved.data[at] + blurred[i]))
      strength.data[at] = 255 - (255 - corrected) * density
    }
    visibility.putImageData(strength, 0, 0)
  } else visibility.putImageData(strength, 0, 0, left, top, right - left, bottom - top)
  output.globalCompositeOperation = 'copy'
  output.drawImage(base, 0, 0)
  output.globalCompositeOperation = 'destination-in'
  output.drawImage(visibility.canvas, 0, 0)
}

function drawBrushPreview(stroke) {
  if (!stroke.context || stroke.raf || drag?.brush !== stroke || stroke.work >= 30_000_000 || stroke.dabs >= 16_384) return
  stroke.raf = requestAnimationFrame(() => {
    stroke.raf = 0
    if (drag?.brush !== stroke) return
    const points = stroke.payload.points
    const step = pressure => Math.max(.25, stroke.payload.size * stroke.payload.spacing *
      brushPressureFactors(stroke.payload, pressure)[0])
    const end = Math.min(stroke.previewIndex + 128, points.length)
    const budget = Math.min(450_000, 30_000_000 - stroke.work)
    let work = 0, dabs = 0
    const maxDabs = Math.min(256, 16_384 - stroke.dabs)
    if (stroke.previewIndex === 0) {
      work += brushPreviewDab(stroke, ...points[0])
      stroke.previewIndex = 1
      dabs++
      stroke.remaining = step(points[0][2])
    }
    while (stroke.previewIndex < end && work < budget && dabs < maxDabs) {
      const index = stroke.previewIndex
      const [x, y, p] = points[index], [ax, ay, ap] = points[index - 1]
      const length = Math.hypot(x - ax, y - ay)
      if (!Number.isFinite(length)) { stroke.previewIndex = points.length; break }
      const lengthLimit = length - Math.max(length * 1e-12, 1e-12)
      if (stroke.remaining < lengthLimit) {
        const t = stroke.remaining / length
        const pressure = ap + (p - ap) * t
        work += brushPreviewDab(stroke, ax + (x - ax) * t, ay + (y - ay) * t, pressure)
        stroke.remaining += step(pressure)
        dabs++
      } else {
        stroke.remaining = Math.max(0, stroke.remaining - length)
        stroke.previewIndex++
      }
    }
    stroke.work += work
    stroke.dabs += dabs
    if (stroke.dirty) {
      const [left, top, right, bottom] = stroke.dirty
      if (stroke.layerMask) composeMaskPreview(stroke, stroke.dirty)
      else {
        stroke.context.putImageData(stroke.maskImage, 0, 0, left, top, right - left, bottom - top)
        const output = stroke.output
        output.globalCompositeOperation = 'copy'
        output.globalAlpha = 1
        output.drawImage(stroke.base, 0, 0)
        output.globalCompositeOperation = stroke.payload.mode === 'erase' ? 'destination-out' : 'source-over'
        output.globalAlpha = stroke.payload.opacity
        output.drawImage(stroke.mask, 0, 0)
      }
      stroke.dirty = null
      if (stroke.layerMask?.feather && !stroke.featherPreviewVisible) {
        stroke.featherPreviewVisible = true
        draw()
      }
    }
    if (stroke.previewIndex < points.length) drawBrushPreview(stroke)
  })
}

function startPhotoStroke(event, stage) {
  const layer = brushTarget()
  const problem = brushSettingsProblem()
  if (!layer) { say('Select an unlocked, visible image layer to paint.'); return }
  const state = activeRetouchSource()
  if (state && (event.altKey || state.sampling)) {
    const source = retouchSourceLayer(state, layer), inverse = source && photoBrushInverse(source)
    if (inverse) setRetouchAnchor(state, layer, source, brushSourcePoint(event, inverse))
    event.preventDefault()
    return
  }
  if (problem) { say(problem); return }
  const inverse = photoBrushInverse(layer)
  if (!inverse) { say('This image transform is too small or large for painting.'); return }
  const point = brushSourcePoint(event, inverse)
  if (!pointInBrushImage(point, layer)) return
  const retouch = state && retouchStrokeSource(state, layer, point)
  if (state && !retouch) return
  const stroke = {layer, retouch, payload: brushPayload(layer, [point], retouch), inverse, previewIndex: 0, remaining: 0, raf: 0, work: 0, dabs: 0}
  drag = {pointer: event.pointerId, revision: doc.revision, brush: stroke}
  stage.focus({preventScroll: true})
  stage.setPointerCapture(event.pointerId)
  event.preventDefault()
  photoBrushCursor = {id: layer.id, point}
  showPhotoBrushCursor()
  if (stroke.payload.op === 'heal' || stroke.payload.op === 'repair') return
  const layerMask = stroke.payload.target === 'mask' ? layer.raster.mask : null
  if (layerMask && !layerMask.enabled) return
  const feather = photoMaskFeather(layerMask)
  const featherAsset = feather && layerMask.feather_asset
  if (feather && !pngAssetPath(featherAsset)) return
  Promise.all([prepareBrushSource(layer), retouch && prepareBrushSource(retouch.source),
    layerMask && prepareBrushSource(layer, layerMask.asset),
    featherAsset && prepareBrushSource(layer, featherAsset)]).then(([base, source, maskBase, featherBase]) => {
    if (drag?.brush !== stroke) return
    const canvas = smallBrushCanvas(layer), mask = smallBrushCanvas(layer)
    const output = canvas.getContext('2d'), context = mask.getContext('2d')
    const color = stroke.payload.color?.slice(1).match(/../g).map(pair => parseInt(pair, 16)) ?? [0, 0, 0]
    const sampled = source?.getContext('2d').getImageData(0, 0, source.width, source.height)
    const maskImage = context.createImageData(mask.width, mask.height)
    const coverage = new Float32Array(mask.width * mask.height)
    Object.assign(stroke, {canvas, context, output, mask, base, color, sampled, maskImage, coverage})
    if (maskBase) {
      const visibility = smallBrushCanvas(layer).getContext('2d')
      const originalMask = maskBase.getContext('2d').getImageData(0, 0, maskBase.width, maskBase.height)
      const maskGray = stroke.payload.mode === 'erase' ? 255 : Math.round((30 * color[0] + 59 * color[1] + 11 * color[2]) / 100)
      stroke.layerMask = {visibility, originalMask, strength: visibility.createImageData(maskBase.width, maskBase.height),
        gray: maskGray, density: layerMask.density}
      if (featherBase) {
        const pixels = maskBase.width * maskBase.height
        stroke.layerMask.feather = {change: new Float32Array(pixels), scratch: new Float32Array(pixels),
          filtered: new Float32Array(pixels),
          saved: featherBase.getContext('2d').getImageData(0, 0, maskBase.width, maskBase.height),
          sigma: Math.sqrt(feather ** 2 + 1 / 6) * Math.max(maskBase.width, maskBase.height) /
            Math.max(layer.raster.width, layer.raster.height)}
      }
      if (!featherBase) composeMaskPreview(stroke, [0, 0, maskBase.width, maskBase.height])
    } else output.drawImage(base, 0, 0)
    if (!featherBase) draw()
    drawBrushPreview(stroke)
  }).catch(() => {})
}

function appendPhotoBrushPoint(stroke, point) {
  if (!point) return true
  const points = stroke.payload.points, prior = points.at(-1)
  if (point[0] === prior[0] && point[1] === prior[1]) return true
  if (points.length >= photoBrushMaxPoints) {
    endPhotoStroke(false)
    say('Stroke was too long. Paint a shorter stroke.')
    return false
  }
  points.push(point)
  return true
}

function movePhotoBrush(event) {
  if (!isPhotoBrush() || drag && drag.pointer !== event.pointerId) return
  const stroke = drag?.brush, layer = stroke?.layer || brushTarget()
  if (!layer || !stroke && !event.target.closest('#sheet')) {
    if (photoBrushCursor) { photoBrushCursor = null; showPhotoBrushCursor() }
    return
  }
  const inverse = stroke?.inverse ?? photoBrushInverse(layer)
  if (!inverse) return
  const point = brushSourcePoint(event, inverse)
  if (stroke) {
    for (const sample of event.getCoalescedEvents?.() ?? []) {
      if (!appendPhotoBrushPoint(stroke, brushSourcePoint(sample, inverse))) return
    }
    if (!appendPhotoBrushPoint(stroke, point)) return
    drawBrushPreview(stroke)
  }
  const hoverPoint = !stroke && point && event.pointerType === 'pen' && !event.buttons ? [point[0], point[1], 1] : point
  photoBrushCursor = hoverPoint ? {id: layer.id, point: hoverPoint} : null
  showPhotoBrushCursor()
}

function endPhotoStroke(commit, event) {
  const {pointer, revision, brush: stroke} = drag
  if (commit && event) {
    const last = stroke.payload.points.at(-1)
    if (!appendPhotoBrushPoint(stroke, brushSourcePoint(event, stroke.inverse, last[2]))) return
  }
  const stage = $('#stage')
  drag = null
  cancelAnimationFrame(stroke.raf)
  if (stage.hasPointerCapture(pointer)) stage.releasePointerCapture(pointer)
  if (event?.pointerType === 'touch' || !commit) photoBrushCursor = null
  draw()
  if (commit && brushTarget()?.id === stroke.layer.id) {
    commitPhotoStroke(stroke.payload, revision, stroke.retouch, stroke.layer)
  }
}

function photoBrushKey(event, key) {
  if (!isPhotoBrush() || event.target.id !== 'stage' || event.ctrlKey || event.metaKey || event.altKey) return false
  const directions = {arrowleft: [-1, 0], arrowright: [1, 0], arrowup: [0, -1], arrowdown: [0, 1]}
  const direction = directions[key]
  if (!direction && key !== ' ') return false
  event.preventDefault()
  const layer = brushTarget(), problem = brushSettingsProblem()
  if (!layer || problem || busy) return true
  const state = activeRetouchSource()
  if (state?.sampling) {
    const source = retouchSourceLayer(state, layer), {width, height} = source.raster
    const point = state.keyboardPoint ?? [Math.floor(width / 2) + .5, Math.floor(height / 2) + .5]
    if (direction) {
      const step = event.shiftKey ? 10 : 1
      point[0] = Math.min(width - .5, Math.max(.5, point[0] + step * direction[0]))
      point[1] = Math.min(height - .5, Math.max(.5, point[1] + step * direction[1]))
      state.keyboardPoint = point
      showPhotoBrushCursor()
    } else if (!event.repeat) setRetouchAnchor(state, layer, source, point)
    return true
  }
  const {width, height} = layer.raster
  const point = photoBrushCursor?.id === layer.id ? photoBrushCursor.point : [Math.floor(width / 2) + .5, Math.floor(height / 2) + .5, 1]
  if (direction) {
    const step = event.shiftKey ? 10 : 1
    point[0] = Math.min(width - .5, Math.max(.5, point[0] + step * direction[0]))
    point[1] = Math.min(height - .5, Math.max(.5, point[1] + step * direction[1]))
    point[2] = 1
    photoBrushCursor = {id: layer.id, point}
    showPhotoBrushCursor()
  } else if (!event.repeat && pointInBrushImage(point, layer)) {
    const retouch = state && retouchStrokeSource(state, layer, point)
    if (!state || retouch) commitPhotoStroke(brushPayload(layer, [[point[0], point[1], 1]], retouch), doc.revision, retouch, layer)
  }
  return true
}

let newRasterTarget, newRasterOpener

function newRasterDialog() {
  return `<dialog id="new-raster" aria-labelledby="new-raster-title">
    <form id="new-raster-form">
      <h2 id="new-raster-title">New image layer</h2>
      <p id="new-raster-board" class="muted"></p>
      <fieldset class="photo-background-fields">
        <label for="new-raster-background">Background</label>
        <select id="new-raster-background" name="background" autofocus>
          <option value="transparent">Transparent</option><option value="white">White</option><option value="custom">Custom color</option>
        </select>
        <label for="new-raster-color" data-background-color hidden>Color</label>
        <input id="new-raster-color" name="background_color" type="color" value="#ffffff" data-background-color hidden disabled>
      </fieldset>
      <p id="new-raster-error" class="png-warning" role="alert" hidden></p>
      <div class="project-form-actions"><button type="button" id="cancel-new-raster">Cancel</button>
        <button type="submit" class="cta">Add layer</button></div>
    </form>
  </dialog>`
}

function syncPhotoBackground(form) {
  const custom = form.elements.background.value === 'custom'
  for (const control of form.querySelectorAll('[data-background-color]')) control.hidden = !custom
  form.elements.background_color.disabled = !custom
}

function photoBackgroundValue(form) {
  const choice = form.elements.background.value
  return choice === 'transparent' ? 'transparent' : choice === 'white' ? '#FFFFFF' : form.elements.background_color.value.toUpperCase()
}

function photoSizeProblem(width, height) {
  width = Math.round(width)
  height = Math.round(height)
  return width > PNG_MAX_SIDE || height > PNG_MAX_SIDE || width * height > PNG_MAX_PIXELS
    ? 'Use dimensions within 16,384 px per side and 9 million pixels total.' : ''
}

function openNewRaster(control) {
  if (mode !== 'photo' || busy || drag) return
  const board = activeBoard(), dialog = $('#new-raster'), form = $('#new-raster-form')
  newRasterTarget = {board: board.id, revision: doc.revision}
  newRasterOpener = control.closest('aside')
  form.reset()
  syncPhotoBackground(form)
  $('#new-raster-board').textContent = `${board.name} · ${Math.round(board.width)} × ${Math.round(board.height)} px`
  const problem = photoSizeProblem(board.width, board.height)
  $('#new-raster-error').textContent = problem
  $('#new-raster-error').hidden = !problem
  form.querySelector('button[type=submit]').disabled = Boolean(problem)
  dialog.showModal()
}

function setupNewRaster() {
  const dialog = $('#new-raster'), form = $('#new-raster-form')
  const error = $('#new-raster-error'), cancel = $('#cancel-new-raster'), submit = form.querySelector('[type=submit]')
  form.elements.background.addEventListener('change', () => syncPhotoBackground(form))
  cancel.addEventListener('click', () => dialog.close())
  dialog.addEventListener('cancel', event => { if (busy) event.preventDefault() })
  dialog.addEventListener('close', () => newRasterOpener?.querySelector('[data-action="photo-new-layer"]')?.focus({preventScroll: true}))
  form.addEventListener('submit', async event => {
    event.preventDefault()
    if (mode !== 'photo' || !newRasterTarget || busy || drag || submit.disabled) return
    const {board, revision} = newRasterTarget
    if (revision !== doc.revision) {
      error.textContent = 'The project changed. Reopen New layer to use the current artboard.'
      error.hidden = false
      return
    }
    const background = photoBackgroundValue(form)
    cancel.disabled = submit.disabled = form.querySelector('fieldset').disabled = true
    error.hidden = true
    const saved = await apply([{op: 'add_raster', id: uniqueLayerId('image'), board, background}], revision, message => {
      error.textContent = message
      error.hidden = false
    })
    cancel.disabled = submit.disabled = form.querySelector('fieldset').disabled = false
    if (saved) {
      grouping = false
      groupPicks.clear()
      focusedGroup = null
      dialog.close()
      panels()
      draw()
    }
  })
}

function photoTools() {
  return `<div class="photo-tools" role="group" aria-label="Photo files">
    <button type="button" data-action="open-png" aria-description="Open JPEG, PNG or OpenRaster as a new project">${icon('folder-open')}Open image…</button>
    <button type="button" class="cta" data-action="place-png" aria-description="Place JPEG or PNG as a layer">${icon('plus')}Place image…</button>
    <button type="button" data-action="photo-new-layer">${icon('layers-3')}New layer…</button>
    <small class="photo-formats muted">JPEG &amp; PNG · Open ORA projects</small>
  </div>`
}

const docsStyles = {
  normal: 'Normal text', 'heading-1': 'Heading 1', 'heading-2': 'Heading 2',
  'heading-3': 'Heading 3', quote: 'Quote',
}
const docsDrafts = new Map()
const paragraphs = () => doc.docs?.paragraphs || []
const docsMaxBytes = 1024 * 1024
const docxMaxBytes = 16 * 1024 * 1024
const docxMime = 'application/vnd.openxmlformats-officedocument.wordprocessingml.document'
const docxScope = 'DOCX keeps paragraph styles and inline formatting. Page layout is omitted.'
const docsMarkLabels = {bold: 'Bold', italic: 'Italic', underline: 'Underline', strike: 'Strikethrough'}
const docsMarks = Object.keys(docsMarkLabels)
let docsPreview = false
const paragraphRuns = item => item?.runs ?? []

function runMarks(run) {
  return Object.fromEntries(docsMarks.filter(mark => typeof run?.[mark] === 'boolean').map(mark => [mark, run[mark]]))
}

function appendDocRun(runs, start, end, marks) {
  if (end <= start || !Object.keys(marks).length) return
  const last = runs.at(-1)
  if (last?.end === start && docsMarks.every(mark => last[mark] === marks[mark])) last.end = end
  else runs.push({start, end, ...marks})
}

function sliceDocRuns(runs, start, end, shift = 0) {
  return runs.filter(run => run.start < end && run.end > start).map(run =>
    ({...run, start: Math.max(run.start, start) + shift, end: Math.min(run.end, end) + shift}))
}

function sameDocRuns(a, b) {
  return a.length === b.length && a.every((run, index) =>
    run.start === b[index].start && run.end === b[index].end && docsMarks.every(mark => run[mark] === b[index][mark]))
}

function preserveDocRuns(old, text, runs) {
  if (!runs.length || old === text) return runs
  const before = [...old], after = [...text]
  const length = Math.min(before.length, after.length)
  let prefix = 0, suffix = 0
  while (prefix < length && before[prefix] === after[prefix]) prefix++
  while (suffix < length - prefix && before[before.length - suffix - 1] === after[after.length - suffix - 1]) suffix++
  const oldEnd = before.length - suffix, newEnd = after.length - suffix
  const inherited = prefix ? prefix - 1 : oldEnd > 0 ? 0 : -1
  const result = sliceDocRuns(runs, 0, prefix)
  appendDocRun(result, prefix, newEnd, runMarks(runs.find(run => run.start <= inherited && inherited < run.end)))
  for (const run of sliceDocRuns(runs, oldEnd, before.length, newEnd - oldEnd)) appendDocRun(result, run.start, run.end, runMarks(run))
  return result
}

function mergeDocRuns(draft, latest, text) {
  const base = preserveDocRuns(draft.baseText, text, draft.baseRuns)
  const local = preserveDocRuns(draft.text, text, draft.runs)
  const saved = preserveDocRuns(latest.text, text, paragraphRuns(latest))
  const layers = [base, local, saved]
  const boundaries = [...new Set(layers.flatMap(runs => runs.flatMap(run => [run.start, run.end])))].sort((a, b) => a - b)
  const indexes = [0, 0, 0], merged = []
  for (let i = 0; i < boundaries.length - 1; i++) {
    const start = boundaries[i], end = boundaries[i + 1]
    const [original, mine, theirs] = layers.map((runs, layer) => {
      while (runs[indexes[layer]]?.end <= start) indexes[layer]++
      const run = runs[indexes[layer]]
      return run?.start <= start ? run : {}
    })
    const marks = {}
    for (const mark of docsMarks) {
      const value = mine[mark] === original[mark] ? theirs[mark] : mine[mark]
      if (value !== undefined) marks[mark] = value
    }
    appendDocRun(merged, start, end, marks)
  }
  return merged
}

function docRunSegments(runs, start, end, visit) {
  let cursor = start
  for (const run of sliceDocRuns(runs, start, end)) {
    if (cursor < run.start) visit(cursor, run.start, {})
    visit(run.start, run.end, runMarks(run))
    cursor = run.end
  }
  if (cursor < end) visit(cursor, end, {})
}

function formattedDocText(text, runs) {
  if (!runs.length) return escape(text)
  const scalars = [...text], chunks = []
  docRunSegments(runs, 0, scalars.length, (start, end, marks) => {
    const content = escape(scalars.slice(start, end).join(''))
    const classes = docsMarks.filter(mark => marks[mark] !== undefined).map(mark => 'doc-' + mark + (marks[mark] ? '' : '-off'))
    chunks.push(classes.length ? `<span class="${classes.join(' ')}">${content}</span>` : content)
  })
  return chunks.join('')
}

function docsMarkSelection() {
  const editor = $('#docs-text')
  if (!editor || editor.hidden || editor.selectionStart === editor.selectionEnd) return null
  return {start: [...editor.value.slice(0, editor.selectionStart)].length,
    end: [...editor.value.slice(0, editor.selectionEnd)].length}
}

function docMarkState(runs, range, style, mark) {
  const values = new Set()
  const inherited = mark === 'bold' && style.startsWith('heading-') || mark === 'italic' && style === 'quote'
  docRunSegments(runs, range.start, range.end, (_, __, marks) => values.add(marks[mark] ?? inherited))
  return values.size > 1 ? 'mixed' : String(values.has(true))
}

function syncDocsFormat() {
  const editor = $('#docs-text'), range = docsMarkSelection()
  const draft = docsDrafts.get(paragraphId), item = paragraphs().find(item => item.id === paragraphId)
  const runs = draft?.runs ?? paragraphRuns(item), style = draft?.style ?? item?.style ?? 'normal'
  const tools = $('#docs-format')
  tools.hidden = !editor
  $('#docs-format-hint').textContent = docsPreview ? 'Styled preview' : !range ? 'Select text to format' : ''
  $('#docs-preview').textContent = docsPreview ? 'Edit text' : 'Preview'
  $('#docs-preview').setAttribute('aria-pressed', String(docsPreview))
  $('#docs-preview').disabled = docsWorking
  for (const mark of [...docsMarks, 'clear']) {
    const button = tools.querySelector('[data-action="docs-format:' + mark + '"]')
    button.disabled = docsWorking || !range || docsComposing
    if (mark !== 'clear') button.setAttribute('aria-pressed', range ? docMarkState(runs, range, style, mark) : 'false')
  }
}

function formatDocsSelection(mark, restoreFocus = true) {
  const range = docsMarkSelection()
  if (!range || docsWorking || docsComposing) return
  const editor = $('#docs-text'), draft = docsDrafts.get(paragraphId), item = paragraphs().find(item => item.id === paragraphId)
  const runs = draft?.runs ?? paragraphRuns(item), style = draft?.style ?? item?.style ?? 'normal'
  const {start, end} = range, result = sliceDocRuns(runs, 0, start)
  if (mark !== 'clear' && docsMarks.includes(mark)) {
    const active = docMarkState(runs, range, style, mark) === 'true'
    docRunSegments(runs, start, end, (from, to, marks) => appendDocRun(result, from, to, {...marks, [mark]: !active}))
  }
  for (const run of sliceDocRuns(runs, end, Infinity)) appendDocRun(result, run.start, run.end, runMarks(run))
  if (result.length > 2048) {
    docsMessage = 'This paragraph can contain up to 2,048 formatted ranges.'
    syncDocsControls()
    return
  }
  writeDocsDraft('runs', result)
  if (restoreFocus) editor.focus({preventScroll: true})
}

const docsEncoder = new TextEncoder()
const textBytes = text => docsEncoder.encode(text).length
const lineBreaks = /\r\n?|\n/
let paragraphId = '', docsWorking = false, docsComposing = false, docsDownload = null
let docsMessage = ''

window.addEventListener('beforeunload', event => {
  if (!docsDrafts.size) return
  event.preventDefault()
  event.returnValue = true
})

function nextParagraphId(taken = new Set([...paragraphs().map(item => item.id), ...docsDrafts.keys()])) {
  let i = 1
  while (taken.has('p-' + i)) i++
  const id = 'p-' + i
  taken.add(id)
  return id
}

function docsOutline() {
  const items = paragraphs()
  return `<div class="panelhead"><h3>Outline</h3>${button('docs-add', 'plus', 'Add paragraph')}</div>
    <div class="docs-outline">${items.map((item, index) => {
      const text = docsDrafts.get(item.id)?.text ?? item.text
      const label = text.trim().slice(0, 90) || 'Empty paragraph'
      return `<button type="button" data-action="docs-select:${escape(item.id)}" data-style="${escape(item.style)}"
        ${item.id === paragraphId ? 'aria-current="true"' : ''} title="${escape(label)}">
        <small>${index + 1}</small><span>${escape(label)}</span>${docsDrafts.has(item.id) ? '<i title="Unsaved draft" aria-label="Unsaved draft"></i>' : ''}</button>`
    }).join('')}${[...docsDrafts.keys()].filter(id => !items.some(item => item.id === id)).map(id =>
      `<button type="button" data-action="docs-select:${escape(id)}" ${id === paragraphId ? 'aria-current="true"' : ''}>
        <small>—</small><span>Removed paragraph</span><i title="Unsaved draft" aria-label="Unsaved draft"></i></button>`).join('')}
      ${!items.length && !docsDrafts.size ? '<p class="muted">Your paragraphs will appear here.</p>' : ''}</div>`
}

function docsInspector() {
  const items = paragraphs(), index = items.findIndex(item => item.id === paragraphId), item = items[index]
  const draft = docsDrafts.get(paragraphId)
  const style = draft?.style ?? item?.style ?? 'normal'
  if (!item && !draft) return `<div class="block"><h3>Paragraph</h3><p class="muted">Select a paragraph to edit its text and style.</p></div>`
  return `<div class="block docs-inspector">
    <label for="docs-style">Paragraph style</label>
    <select id="docs-style">${Object.entries(docsStyles).map(([value, label]) =>
      `<option value="${value}" ${style === value ? 'selected' : ''}>${label}</option>`).join('')}</select>
    <div class="docs-order" role="group" aria-label="Paragraph order">
      <button type="button" data-action="docs-move:up" ${index <= 0 || draft ? 'disabled' : ''} aria-label="Move paragraph up">↑ Up</button>
      <button type="button" data-action="docs-move:down" ${index < 0 || index >= items.length - 1 || draft ? 'disabled' : ''} aria-label="Move paragraph down">↓ Down</button>
    </div>
    <button type="button" class="docs-delete" data-action="docs-remove" ${!item || draft ? 'disabled' : ''}>${icon('trash-2')}Delete paragraph</button>
  </div>`
}

function docsPaper() {
  const items = paragraphs(), draft = docsDrafts.get(paragraphId)
  const item = items.find(item => item.id === paragraphId)
  const style = draft?.style ?? item?.style ?? 'normal'
  const renderEditor = () => `<div class="docs-writing" data-style="${escape(style)}">
    <textarea id="docs-text" aria-label="${item ? 'Edit paragraph ' + (items.indexOf(item) + 1) : 'Edit recovered draft'}"
      aria-describedby="docs-hint" placeholder="¶" rows="1" spellcheck="true" ${docsPreview ? 'hidden' : ''}></textarea><div class="docs-text-preview" ${docsPreview ? '' : 'hidden'}>${
      formattedDocText(draft?.text ?? item?.text ?? '', draft?.runs ?? paragraphRuns(item)) || '<span class="docs-placeholder">¶</span>'}</div>
  </div>`
  return items.map((item, index) => (item.id === paragraphId ? renderEditor() : `<button type="button"
    class="docs-line" data-style="${escape(docsDrafts.get(item.id)?.style ?? item.style)}"
    data-action="docs-edit:${escape(item.id)}"
    aria-label="Edit paragraph ${index + 1}${docsDrafts.has(item.id) ? ', unsaved draft' : ''}">${formattedDocText(docsDrafts.get(item.id)?.text ?? item.text, docsDrafts.get(item.id)?.runs ?? paragraphRuns(item)) || '<span class="docs-placeholder" aria-hidden="true">¶</span>'}</button>`) + docsPageBreak(item)).join('')
    + (!item && draft ? renderEditor() : '')
    + (!items.length && !draft ? `<div class="docs-empty">
      <h2>Start writing</h2><p>Opening a file creates a separate project.</p>
      <div><button type="button" class="cta" data-action="docs-add">${icon('plus')}Add paragraph</button>
      <button type="button" data-action="docs-open">${icon('folder-open')}Open TXT or DOCX…</button></div>
      <small class="docs-file-scope">${docxScope}</small>
    </div>` : '')
}

function syncDocsControls() {
  const draft = docsDrafts.get(paragraphId)
  const item = paragraphs().find(item => item.id === paragraphId)
  const stale = Boolean(draft && draft.revision !== doc.revision)
  $('#docs-save').disabled = !draft || stale || docsWorking
  $('#docs-discard').hidden = !draft
  $('#docs-discard').disabled = docsWorking
  const conflict = $('#docs-conflict')
  conflict.hidden = !stale
  if (stale) {
    const saved = $('#docs-saved-text')
    saved.dataset.style = item?.style ?? 'normal'
    saved.innerHTML = item?.text ? formattedDocText(item.text, paragraphRuns(item)) : item ? 'Empty paragraph' : 'Paragraph removed'
    $('#docs-saved-style').textContent = item ? docsStyles[item.style] : ''
    $('#docs-review').textContent = item ? 'Use draft on current revision' : 'Keep draft as new paragraph'
  }
  $('#docs-state').textContent = docsWorking ? 'Saving…' : docsDrafts.size
    ? `${docsDrafts.size} unsaved ${docsDrafts.size === 1 ? 'draft' : 'drafts'}` : 'Saved'
  $('#docs-message').textContent = docsMessage
  $('#docs-message').hidden = !docsMessage
  $('#docs-stage').classList.toggle('docs-has-drafts', docsDrafts.size > 0)
  for (const action of ['up', 'down']) {
    const button = $('#inspector [data-action="docs-move:' + action + '"]')
    const index = paragraphs().indexOf(item)
    if (button) button.disabled = !item || Boolean(draft) || (action === 'up' ? index <= 0 : index >= paragraphs().length - 1)
  }
  const styleField = $('#docs-style')
  if (styleField) styleField.disabled = docsWorking
  const remove = $('#inspector [data-action="docs-remove"]')
  if (remove) remove.disabled = !item || Boolean(draft)
  $('#docs-export').disabled = !doc.docs || Boolean(docsDownload)
  $('#docs-export-note').textContent = docsDrafts.size ? 'Downloads exclude unsaved drafts.' : 'Downloads the saved revision.'
  syncDocsFormat()
  syncMerge()
}

function renderDocs() {
  const items = paragraphs()
  const prior = $('#docs-text')
  const focused = document.activeElement === prior && prior
  const selected = prior?.dataset.id
  const oldRange = focused && [prior.selectionStart, prior.selectionEnd, prior.selectionDirection]
  if (!items.some(item => item.id === paragraphId) && !docsDrafts.has(paragraphId)) paragraphId = items[0]?.id || ''
  $('#layers').innerHTML = docsOutline()
  $('#inspector').innerHTML = `<div class="tabs"><button data-action="tab:design" class="${tab === 'design' ? 'active' : ''}">Paragraph</button>
    <button data-action="tab:layers" class="mobile ${tab === 'layers' ? 'active' : ''}">Outline</button></div>
    ${tab === 'layers' ? docsOutline() : docsInspector()}`
  $('#docs-paper').innerHTML = docsPaper()
  const editor = $('#docs-text')
  if (editor) {
    const item = items.find(item => item.id === paragraphId)
    editor.dataset.id = paragraphId
    editor.value = docsDrafts.get(paragraphId)?.text ?? item?.text ?? ''
    editor.readOnly = docsWorking
    if (focused && selected === paragraphId) {
      editor.focus({preventScroll: true})
      editor.setSelectionRange(...oldRange)
    }
    sizeDocsEditor(editor)
  }
  syncDocsControls()
}

function sizeDocsEditor(editor) {
  if (editor.hidden) return
  editor.style.height = 'auto'
  editor.style.height = `${editor.scrollHeight + 2}px`
}

function writeDocsDraft(field, value) {
  const item = paragraphs().find(item => item.id === paragraphId)
  if (docsWorking || (!item && !docsDrafts.has(paragraphId))) return
  const draft = docsDrafts.get(paragraphId) || {
    text: item.text, style: item.style, runs: paragraphRuns(item),
    baseText: item.text, baseStyle: item.style, baseRuns: paragraphRuns(item), revision: doc.revision,
  }
  if (field === 'text') draft.runs = preserveDocRuns(draft.text, value, draft.runs)
  draft[field] = value
  if (item && draft.revision === doc.revision && draft.text === item.text && draft.style === item.style && sameDocRuns(draft.runs, paragraphRuns(item))) docsDrafts.delete(paragraphId)
  else docsDrafts.set(paragraphId, draft)
  docsMessage = ''
  $('#layers').innerHTML = docsOutline()
  if (tab === 'layers') $('#inspector .docs-outline').replaceWith(document.createRange().createContextualFragment(docsOutline()).querySelector('.docs-outline'))
  const editor = $('#docs-text')
  if (editor) {
    editor.parentElement.dataset.style = draft.style
    if (docsPreview) $('.docs-text-preview').innerHTML = formattedDocText(draft.text, draft.runs) || '<span class="docs-placeholder">¶</span>'
    sizeDocsEditor(editor)
  }
  syncDocsControls()
}

function focusDocsParagraph(id, editText = false) {
  docsPreview = false
  paragraphId = id
  docsMessage = ''
  panels()
  const editor = $('#docs-text')
  if (editor) {
    editor.scrollIntoView({block: 'nearest'})
    if (editText) editor.focus({preventScroll: true})
  }
}

async function docsApply(changes, revision, after) {
  if (docsWorking || busy) return
  if (docsComposing) return
  docsWorking = true
  docsMessage = ''
  const editor = $('#docs-text')
  if (editor) editor.readOnly = true
  syncDocsControls()
  try {
    if (await apply(changes, revision, message => { docsMessage = message; say(message) })) {
      after()
      if (mergeVisible() && mergeSheet) {
        const previous = mergePreview?.sheet === mergeSheet ? mergePreview : null
        loadMerge(previous?.record ?? 1, !previous)
      }
    }
  } finally {
    docsWorking = false
    if (mode === 'docs') panels()
  }
}

async function saveDocsParagraph(insert = false) {
  const id = paragraphId, draft = docsDrafts.get(id)
  if (!draft || draft.revision !== doc.revision || docsWorking || busy) return
  let offset = 0
  const separators = draft.text.match(/\r\n?|\n/g) ?? []
  const lines = draft.text.split(lineBreaks).map((text, index) => {
    const end = offset + [...text].length
    const runs = sliceDocRuns(draft.runs, offset, end, -offset)
    offset = end + (separators[index]?.length ?? 0)
    return {text, runs}
  })
  const items = paragraphs()
  const item = items.find(item => item.id === id)
  const taken = new Set([...items.map(item => item.id), ...docsDrafts.keys()])
  const fail = message => { docsMessage = message; syncDocsControls() }
  if (items.length + lines.length - Number(Boolean(item)) > 4096) return fail('A document can contain up to 4,096 paragraphs.')
  if (lines.some(({text}) => /[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f-\u009f]/.test(text))) return fail('Remove control characters before saving.')
  if (lines.some(({runs}) => runs.length > 2048)) return fail('Each paragraph can contain up to 2,048 formatted ranges.')
  if (lines.some(({text}) => textBytes(text) > 65536)) return fail('Each paragraph can contain up to 64 KiB of text.')
  if (items.reduce((size, item) => item.id === id ? size : size + textBytes(item.text), 0)
      + lines.reduce((size, {text}) => size + textBytes(text), 0) > docsMaxBytes) return fail('A document can contain up to 1 MiB of text.')
  const first = item?.id ?? nextParagraphId(taken)
  const changes = [{op: item ? 'set_paragraph' : 'add_paragraph', id: first, ...lines[0], style: draft.style}]
  let tail = first
  for (const line of lines.slice(1)) {
    const next = nextParagraphId(taken)
    changes.push({op: 'add_paragraph', id: next, after: tail, ...line, style: 'normal'})
    tail = next
  }
  await docsApply(changes, draft.revision, () => {
    docsDrafts.delete(id)
    if (insert) docsPreview = false
    paragraphId = insert ? changes[1]?.id ?? first : first
  })
  if (mode === 'docs' && !docsDrafts.has(id)) {
    const editor = $('#docs-text')
    editor?.scrollIntoView({block: 'nearest'})
    editor?.focus({preventScroll: true})
    if (insert) editor?.setSelectionRange(0, 0)
  }
}

async function docsAction(action, value, control) {
  if (action === 'docs-open') {
    if (!busy && !importing && !drag) {
      const menu = $('#project-menu')
      if (menu.matches(':popover-open')) menu.hidePopover()
      $('#open-doc-file').click()
    }
    return
  }
  if (mode !== 'docs' || docsView !== 'document' || docsWorking || busy) return
  if (action === 'docs-select' || action === 'docs-edit') {
    const compactOutline = control.closest('#inspector') && tab === 'layers'
    if (compactOutline) {
      tab = 'design'
      if (matchMedia('(max-width: 640px)').matches) $('#inspector').classList.remove('show')
    }
    focusDocsParagraph(value, action === 'docs-edit' || compactOutline)
  } else if (action === 'docs-format') {
    formatDocsSelection(value, document.activeElement === $('#docs-text'))
  } else if (action === 'docs-preview') {
    docsPreview = !docsPreview
    renderDocs()
    if (!docsPreview) $('#docs-text')?.focus({preventScroll: true})
  } else if (action === 'docs-save') {
    await saveDocsParagraph()
  } else if (action === 'docs-discard') {
    docsDrafts.delete(paragraphId)
    focusDocsParagraph(paragraphId, true)
  } else if (action === 'docs-review') {
    const draft = docsDrafts.get(paragraphId)
    if (!draft) return
    const latest = paragraphs().find(item => item.id === paragraphId)
    if (latest) {
      const text = draft.text === draft.baseText ? latest.text : draft.text
      draft.runs = mergeDocRuns(draft, latest, text)
      draft.text = text
      draft.baseRuns = paragraphRuns(latest)
      if (draft.style === draft.baseStyle) draft.style = latest.style
      draft.baseText = latest.text
      draft.baseStyle = latest.style
      if (draft.text === latest.text && draft.style === latest.style && sameDocRuns(draft.runs, paragraphRuns(latest))) docsDrafts.delete(paragraphId)
    }
    draft.revision = doc.revision
    panels()
    if (docsDrafts.has(paragraphId)) $('#docs-save').focus()
    else $('#docs-text')?.focus()
  } else if (action === 'docs-add') {
    const id = nextParagraphId()
    const after = paragraphs().some(item => item.id === paragraphId) ? paragraphId : undefined
    await docsApply([{op: 'add_paragraph', id, text: '', after}], doc.revision, () => { paragraphId = id })
    if (mode === 'docs' && paragraphId === id) focusDocsParagraph(id, true)
  } else if (action === 'docs-remove' || action === 'docs-move') {
    if (docsDrafts.has(paragraphId)) return
    const items = paragraphs(), index = items.findIndex(item => item.id === paragraphId)
    if (index < 0) return
    const removing = action === 'docs-remove'
    const target = index + (value === 'up' ? -1 : 1)
    if (!removing && (target < 0 || target >= items.length)) return
    await docsApply([removing ? {op: 'remove_paragraph', id: paragraphId}
      : {op: 'move_paragraph', id: paragraphId, index: target}], doc.revision, () => {
      if (removing) paragraphId = (items[index + 1] || items[index - 1])?.id || ''
    })
  } else if (action === 'docs-download') {
    await downloadDocs(value)
  }
}

async function importDocs(event) {
  const input = event.currentTarget, file = input.files[0]
  input.value = ''
  if (!file || busy || importing) return
  const format = file.name.match(/\.(txt|docx)$/i)?.[1].toLowerCase()
  if (!format) { say('Choose a .txt or .docx file'); return }
  const isDocx = format === 'docx'
  if (file.size > (isDocx ? docxMaxBytes : docsMaxBytes)) {
    say(isDocx ? 'Choose a DOCX file of at most 16 MiB' : 'Choose a TXT file of at most 1 MiB')
    return
  }
  importing = true
  try {
    const created = await request('/import-' + format, {method: 'POST',
      headers: {'Content-Type': isDocx ? docxMime : 'text/plain', 'X-Liris-Filename': encodeURIComponent(file.name)},
      body: file})
    if (!/^\/projects\/[a-f0-9]{32}\/$/.test(created.url)) throw new Error('Studio did not return a valid project')
    location.assign(created.url + '#workspace=docs')
  } catch (error) {
    say(error.message)
  } finally {
    importing = false
  }
}

async function downloadDocs(format) {
  if (!doc.docs || docsDownload || !['txt', 'md', 'docx'].includes(format)) return
  $('#docs-export-menu').hidePopover()
  const controller = new AbortController()
  docsDownload = controller
  syncDocsControls()
  try {
    const response = await fetch(`${projectPrefix}/export.${format}?revision=${doc.revision}`, {signal: controller.signal})
    if (!response.ok) await jsonReply(response)
    const blob = await response.blob()
    if (controller.signal.aborted) return
    const name = project.filename.replace(/\.[^.]+$/, '') + '.' + format
    saveDownload(blob, name)
  } catch (error) {
    if (!controller.signal.aborted) {
      say(error.message)
      if (mode === 'docs') { docsMessage = error.message; syncDocsControls() }
    }
  } finally {
    if (docsDownload === controller) docsDownload = null
    if (mode === 'docs') syncDocsControls()
  }
}

const sheetColumns = 256, sheetRows = 65_536
const sheetCellWidth = 118, sheetCellHeight = 28, sheetRowHead = 47
const delimitedTypes = {csv: 'text/csv', tsv: 'text/tab-separated-values',
  xlsx: 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet'}
const delimitedMaxBytes = 4 * 1024 * 1024
let sheetDownload
const sheetRangeLimit = 16_384, sheetInputLimit = 4096
const sheetDrafts = new Map(), sheetPositions = new Map()
let docsView = 'document', sheetId = '', sheetActive = [0, 0], sheetAnchor = [0, 0]
let sheetWorking = false, sheetMessage = '', sheetDialogTarget, sheetPasteTarget, sheetGridFrame = 0

const workbookSheets = () => doc.docs?.sheets ?? []
const currentSheet = () => workbookSheets().find(sheet => sheet.id === sheetId)
const sheetColumnName = index => index < 26 ? String.fromCharCode(65 + index)
  : String.fromCharCode(64 + Math.floor(index / 26), 65 + index % 26)
const sheetAddress = ([column, row]) => sheetColumnName(column) + (row + 1)
const sameCell = (a, b) => a[0] === b[0] && a[1] === b[1]

function parseSheetAddress(value) {
  const match = /^([A-Z]{1,2})([1-9]\d{0,4})$/i.exec(value.trim())
  if (!match) return null
  let column = 0
  for (const letter of match[1].toUpperCase()) column = column * 26 + letter.charCodeAt(0) - 64
  const row = Number(match[2])
  return column <= sheetColumns && row <= sheetRows ? [column - 1, row - 1] : null
}

function sheetBounds() {
  const [ax, ay] = sheetAnchor, [bx, by] = sheetActive
  return {left: Math.min(ax, bx), top: Math.min(ay, by), right: Math.max(ax, bx), bottom: Math.max(ay, by)}
}

function selectedSheetRange() {
  const {left, top, right, bottom} = sheetBounds()
  const start = sheetAddress([left, top]), end = sheetAddress([right, bottom])
  return start === end ? start : `${start}:${end}`
}

const sheetCell = (sheet, address) => sheet?.cells?.[address]
const sheetDraftKey = (id, address) => `${id}:${address}`
const selectedSheetDraft = () => sheetDrafts.get(sheetDraftKey(sheetId, sheetAddress(sheetActive)))

function restoreSheetRoute() {
  const params = new URLSearchParams(location.hash.slice(1))
  const view=params.get('view')
  docsView = ['sheets','slides'].includes(view) ? view : 'document'
  if (docsView==='slides') slideId=params.get('slide') || ''
  if (docsView === 'sheets') {
    sheetId = params.get('sheet') || ''
    sheetActive = parseSheetAddress(params.get('cell') || '') ?? [0, 0]
    sheetAnchor = sheetActive
    if (sheetId) sheetPositions.set(sheetId, {active: sheetActive, anchor: sheetAnchor})
  }
}

function openDelimited() {
  if (busy || importing || drag) return
  const menu = $('#project-menu')
  if (menu.matches(':popover-open')) menu.hidePopover()
  $('#open-delimited-file').click()
}

async function importDelimited(event) {
  const input = event.currentTarget, file = input.files[0]
  input.value = ''
  if (!file || busy || importing) return
  const extension = file.name.match(/\.(csv|tsv|xlsx)$/i)?.[1].toLowerCase()
  const format = extension || Object.keys(delimitedTypes).find(key => file.type === delimitedTypes[key])
  if (!format) { say('Choose a CSV, TSV or XLSX file.'); return }
  const maxBytes = format === 'xlsx' ? 16 * 1024 * 1024 : delimitedMaxBytes
  if (file.size > maxBytes) { say(`Choose a ${format.toUpperCase()} file of at most ${maxBytes / (1024 * 1024)} MiB.`); return }
  importing = true
  try {
    const created = await request('/import-' + format, {method: 'POST',
      headers: {'Content-Type': delimitedTypes[format], 'X-Liris-Filename': encodeURIComponent(file.name)}, body: file})
    if (!/^\/projects\/[a-f0-9]{32}\/$/.test(created.url)) throw new Error('Studio did not return a valid project')
    location.assign(created.url + '#workspace=docs&view=sheets' + (format === 'xlsx' ? '' : '&sheet=sheet-1'))
  } catch (error) {
    say(error.message || 'Could not open the file.')
  } finally {
    importing = false
  }
}

function syncSheetExport() {
  const trigger = $('#sheet-export'), menu = $('#sheet-export-menu')
  const active = mode === 'docs' && docsView === 'sheets'
  const sheet = active && doc && currentSheet()
  trigger.hidden = !active
  trigger.disabled = !sheet
  if (!sheet) {
    closeSheetExport()
    return
  }
  if (sheetDownload && sheetDownload.id !== sheet.id) closeSheetExport()
  if (menu.matches(':popover-open')) {
    $('#sheet-export-name').textContent = sheet.name
    const draft = sheetDrafts.size > 0
    $('#sheet-export-note').textContent = draft
      ? 'CSV and TSV export calculated values. Downloads exclude unsaved edits.'
      : 'CSV and TSV export calculated values from the saved sheet.'
    for (const option of menu.querySelectorAll('button')) option.disabled = Boolean(sheetDownload)
  }
}

function closeSheetExport() {
  sheetDownload?.controller.abort()
  const menu = $('#sheet-export-menu')
  if (menu?.matches(':popover-open')) menu.hidePopover()
}

function setupSheetExport() {
  const menu = $('#sheet-export-menu')
  menu.addEventListener('beforetoggle', event => {
    if (event.newState === 'closed') sheetDownload?.controller.abort()
    else {
      $('#sheet-export-status').hidden = $('#sheet-export-error').hidden = true
      $('#sheet-export-name').textContent = currentSheet()?.name ?? ''
    }
  })
  menu.addEventListener('toggle', syncSheetExport)
}

async function exportSheet(format) {
  const sheet = currentSheet()
  if (mode !== 'docs' || docsView !== 'sheets' || !sheet || sheetDownload || busy || !Object.hasOwn(delimitedTypes, format)) return
  const {id} = sheet, revision = doc.revision, controller = new AbortController()
  const menu = $('#sheet-export-menu')
  const status = $('#sheet-export-status'), error = $('#sheet-export-error')
  sheetDownload = {id, controller}
  error.hidden = true
  status.textContent = 'Preparing ' + format.toUpperCase() + '…'
  status.hidden = false
  syncSheetExport()
  try {
    const query = new URLSearchParams({revision})
    if (format !== 'xlsx') query.set('sheet', id)
    const response = await fetch(`${projectPrefix}/export.${format}?${query}`, {signal: controller.signal})
    if (!response.ok) await jsonReply(response)
    if (response.headers.get('Content-Type')?.split(';')[0] !== delimitedTypes[format]) {
      throw new Error('Studio did not return a valid ' + format.toUpperCase() + ' download.')
    }
    const blob = await response.blob()
    if (format === 'xlsx') {
      const [p, k, third, fourth] = new Uint8Array(await blob.slice(0, 4).arrayBuffer())
      if (p !== 0x50 || k !== 0x4b || third !== 3 || fourth !== 4) {
        throw new Error('Studio did not return a valid XLSX workbook.')
      }
    }
    if (controller.signal.aborted || mode !== 'docs' || docsView !== 'sheets' || currentSheet()?.id !== id) return
    const attachment = response.headers.get('Content-Disposition')?.match(/^attachment; filename="([a-z0-9._-]+)"$/i)?.[1]
    const filename = attachment?.endsWith('.' + format) ? attachment
      : project.filename.replace(/\.[^.]+$/, '').slice(0, 96) + (format === 'xlsx' ? '' : '-' + id.slice(0, 96)) + '.' + format
    saveDownload(blob, filename)
    sheetDownload = null
    if (menu.matches(':popover-open')) menu.hidePopover()
    $('#sheet-export').focus({preventScroll: true})
  } catch (failure) {
    if (!controller.signal.aborted) {
      error.textContent = failure.message || 'Could not export this sheet.'
      error.hidden = false
      if (!menu.matches(':popover-open')) say(error.textContent)
    }
  } finally {
    if (sheetDownload?.controller === controller) sheetDownload = null
    status.hidden = true
    syncSheetExport()
    if (!error.hidden && menu.matches(':popover-open')) {
      menu.querySelector('[data-action="sheet-export:' + format + '"]')?.focus({preventScroll: true})
    }
  }
}

let sheetAttachment, sheetAttaching = false

function sheetAttachmentDialog() {
  return `<dialog id="sheet-attach-dialog" aria-labelledby="sheet-attach-heading">
    <form id="sheet-attach-form">
      <h2 id="sheet-attach-heading">Add sheet from file</h2>
      <p id="sheet-attach-description">Add a CSV or TSV to this project.</p>
      <label for="sheet-attach-file">CSV or TSV file</label>
      <input id="sheet-attach-file" type="file" accept=".csv,.tsv,text/csv,text/tab-separated-values" required>
      <label for="sheet-attach-name">Sheet name</label>
      <input id="sheet-attach-name" type="text" name="name" required>
      <label class="sheet-attach-option" for="sheet-attach-text">
        <input id="sheet-attach-text" type="checkbox" aria-describedby="sheet-attach-text-help">
        <span>Keep values as text<small id="sheet-attach-text-help">Preserves leading zeroes and decimal spelling, such as 009 and 5.00.</small></span>
      </label>
      <p id="sheet-attach-error" role="alert" hidden></p>
      <div class="sheet-dialog-actions">
        <button type="button" data-action="sheet-attach-cancel">Cancel</button>
        <button type="button" id="sheet-attach-review" data-action="sheet-attach-review" hidden>Use current revision</button>
        <button type="submit" class="cta" id="sheet-attach-submit">Add sheet</button>
      </div>
    </form>
  </dialog>`
}

function openSheetAttachment(recipients) {
  if (mode !== 'docs' || busy || importing || sheetWorking || sheetAttaching) return
  if (workbookSheets().length >= 16) {
    say('This project already has 16 sheets.')
    return
  }
  const dialog = $('#sheet-attach-dialog')
  $('#sheet-attach-form').reset()
  $('#sheet-attach-text').checked = recipients
  $('#sheet-attach-heading').textContent = recipients ? 'Add recipients from file' : 'Add sheet from file'
  $('#sheet-attach-description').textContent = recipients
    ? 'Add a CSV or TSV to this project. Use the first nonblank row for field names.'
    : 'Add a CSV or TSV to this project.'
  sheetAttachment = {recipients, revision: doc.revision}
  sheetAttachmentError('')
  syncSheetAttachment()
  dialog.showModal()
  $('#sheet-attach-file').focus()
}

function sheetAttachmentError(message) {
  const output = $('#sheet-attach-error')
  output.textContent = message
}

function syncSheetAttachment() {
  if (!sheetAttachment) return
  const stale = sheetAttachment.revision !== doc.revision || sheetAttachment.conflict
  $('#sheet-attach-review').hidden = !stale || sheetAttaching
  $('#sheet-attach-submit').disabled = sheetAttaching || stale
  $('#sheet-attach-submit').textContent = sheetAttaching ? 'Adding…' : 'Add sheet'
  $('#sheet-attach-form [data-action="sheet-attach-cancel"]').disabled = sheetAttaching
  for (const id of ['#sheet-attach-file', '#sheet-attach-name', '#sheet-attach-text']) $(id).disabled = sheetAttaching
  if (stale && !sheetAttaching) {
    sheetAttachmentError('The project changed. Use the current revision to keep your file and review the import.')
  }
}

function attachmentFormat(file) {
  return file.name.match(/\.(csv|tsv)$/i)?.[1].toLowerCase()
    || ['csv', 'tsv'].find(format => delimitedTypes[format] === file.type)
}

function setupSheetAttachment() {
  const dialog = $('#sheet-attach-dialog')
  dialog.addEventListener('cancel', event => { if (sheetAttaching) event.preventDefault() })
  dialog.addEventListener('close', () => { sheetAttachment = null })
  $('#sheet-attach-form').addEventListener('submit', attachSheet)
  $('#sheet-attach-file').addEventListener('change', event => {
    const file = event.target.files[0]
    if (!file || !sheetAttachment) return
    const name = $('#sheet-attach-name')
    if (!name.value || name.value === sheetAttachment.suggestedName) {
      const original = file.name.replace(/\.(csv|tsv)$/i, '').replace(/\p{Cc}/gu, ' ').trim() || 'Imported sheet'
      const encoder = new TextEncoder()
      const letters = [...original].slice(0, 246)
      while (encoder.encode(letters.join('')).length > 246) letters.pop()
      const base = letters.join('').trimEnd()
      const used = new Set(workbookSheets().map(sheet => sheet.name.trim().toLowerCase()))
      let title = base, suffix = 2
      while (used.has(title.toLowerCase())) title = base + ' (' + suffix++ + ')'
      name.value = sheetAttachment.suggestedName = title
    }
    if (sheetAttachment.revision === doc.revision && !sheetAttachment.conflict) sheetAttachmentError('')
    if (!attachmentFormat(file)) sheetAttachmentError('Choose a CSV or TSV file.')
    else if (file.size > delimitedMaxBytes) sheetAttachmentError('Choose a file of at most 4 MiB.')
  })
}

async function attachSheet(event) {
  event.preventDefault()
  if (!sheetAttachment || sheetAttaching || busy || importing || sheetAttachment.conflict || sheetAttachment.revision !== doc.revision) return
  const {recipients, revision} = sheetAttachment
  const file = $('#sheet-attach-file').files[0]
  const format = file && attachmentFormat(file), name = $('#sheet-attach-name').value.trim()
  if (!format) return sheetAttachmentError('Choose a CSV or TSV file.')
  if (file.size > delimitedMaxBytes) return sheetAttachmentError('Choose a file of at most 4 MiB.')
  if (!name || new TextEncoder().encode(name).length > 256 || /\p{Cc}/u.test(name)) {
    return sheetAttachmentError('Enter a sheet name of at most 256 UTF-8 bytes without control characters.')
  }
  if (workbookSheets().length >= 16) return sheetAttachmentError('This project already has 16 sheets.')
  let number = 1
  while (workbookSheets().some(sheet => sheet.id === 'sheet-' + number)) number++
  const id = 'sheet-' + number
  const query = new URLSearchParams({id, revision, name})
  if ($('#sheet-attach-text').checked) query.set('as_text', 'true')
  sheetAttaching = true
  syncSheetAttachment()
  sheetAttachmentError('')
  let added = false
  try {
    const response = await fetch(`${projectPrefix}/import-sheet.${format}?${query}`, {method: 'POST',
      headers: {'Content-Type': delimitedTypes[format]}, body: file})
    if (response.status === 409) sheetAttachment.conflict = true
    const result = await jsonReply(response)
    added = true
    if (result.sheet !== id) throw new Error('Studio returned an unexpected sheet ID.')
    await reloadState()
    $('#sheet-attach-dialog').close()
    if (recipients && mergeVisible()) {
      stopMergeRequests()
      mergeSheet = id
      mergePreview = null
      loadMerge(1, true)
      $('#merge-sheet').focus()
    } else if (mode === 'docs' && docsView === 'sheets') {
      switchSheet(id)
      $('#sheet-grid').focus({preventScroll: true})
    }
    say(`Added “${name}”.`)
  } catch (error) {
    if (added) {
      $('#sheet-attach-dialog').close()
      say('The sheet was added. Refresh Studio to see the saved workbook.')
    } else sheetAttachmentError(error.message || 'Could not add this sheet.')
  } finally {
    sheetAttaching = false
    syncSheetAttachment()
  }
}

async function reviewSheetAttachment() {
  if (!sheetAttachment || sheetAttaching) return
  const target = sheetAttachment
  try {
    await reloadState()
    if (sheetAttachment !== target) return
    target.conflict = false
    target.revision = doc.revision
    sheetAttachmentError('')
    syncSheetAttachment()
    $('#sheet-attach-submit').focus()
  } catch (error) {
    sheetAttachmentError(error.message)
  }
}

const sheetFormatDefaults = {
  bold: false, italic: false, underline: false, strike: false, color: 'auto', fill: 'auto',
  align: 'auto', number_format: 'general', decimals: 2,
}
const sheetFormatMarks = {bold: 'Bold', italic: 'Italic', underline: 'Underline', strike: 'Strikethrough'}
const sheetColor = /^#[a-f\d]{6}$/i
let sheetFormatTarget

function sheetFormatDialog() {
  const formats = {general: 'General', number: 'Number', percent: 'Percentage', currency: 'Currency'}
  return `<dialog id="sheet-format-dialog" aria-labelledby="sheet-format-title">
    <form id="sheet-format-form">
      <h2 id="sheet-format-title">Format cells</h2>
      <p id="sheet-format-range"></p>
      <fieldset id="sheet-format-fields">
        <div class="sheet-format-marks" role="group" aria-label="Text emphasis">
          ${Object.entries(sheetFormatMarks).map(([key,label]) => `<button type="button" id="sheet-format-${key}"
            data-sheet-mark="${key}" aria-pressed="false" aria-label="${label}" title="${label}">${key === 'strike' ? 'S' : label[0]}</button>`).join('')}
        </div>
        <div class="sheet-format-pair">
          ${[['color','Text color'],['fill','Cell fill']].map(([key,label]) => `<div class="sheet-format-color">
            <label for="sheet-format-${key}">${label}</label>
            <div><input id="sheet-format-${key}" name="${key}" type="color">
              <button type="button" data-sheet-auto="${key}" aria-label="Reset ${label.toLowerCase()} to automatic">Auto</button>
              <span id="sheet-format-${key}-state"></span></div>
          </div>`).join('')}
        </div>
        <div class="sheet-format-pair">
          <label>Alignment<select id="sheet-format-align" name="align"><option value="" disabled>Mixed</option>
            ${['auto','left','center','right'].map(value => `<option value="${value}">${value[0].toUpperCase() + value.slice(1)}</option>`).join('')}</select></label>
          <label>Number format<select id="sheet-format-number" name="number_format"><option value="" disabled>Mixed</option>
            ${Object.entries(formats).map(([value,label])=>`<option value="${value}">${label}</option>`).join('')}</select></label>
        </div>
        <label class="sheet-format-decimals">Decimal places<input type="number" id="sheet-format-decimals" name="decimals" min="0" max="9" step="1" inputmode="numeric"></label>
      </fieldset>
      <p id="sheet-format-status" role="status" hidden></p>
      <div class="sheet-format-actions">
        <button type="button" id="sheet-format-clear">Clear formatting</button>
        <button type="button" id="sheet-format-review" hidden>Review latest</button>
        <button type="button" id="sheet-format-cancel">Cancel</button>
        <button type="submit" id="sheet-format-apply" class="cta">Apply</button>
      </div>
    </form>
  </dialog>`
}

function sheetStyleDisplay(style) {
  if (!style) return ''
  const color = sheetColor.test(style.color) ? style.color : ''
  const fill = sheetColor.test(style.fill) ? style.fill : ''
  const align = ['left','center','right'].includes(style.align) ? style.align : ''
  let automatic = ''
  if (fill && !color) {
    const [r,g,b] = fill.slice(1).match(/../g).map(byte => {
      const value = parseInt(byte, 16) / 255
      return value <= .04045 ? value / 12.92 : ((value + .055) / 1.055) ** 2.4
    })
    automatic = .2126 * r + .7152 * g + .0722 * b > .179 ? '#151a18' : '#ffffff'
  }
  return [color || automatic ? `--cell-color:${color || automatic}` : '', fill ? `--cell-fill:${fill}` : '',
    align ? `text-align:${align}` : '', style.bold ? 'font-weight:700' : '', style.italic ? 'font-style:italic' : '',
    style.underline || style.strike ? `text-decoration:${[style.underline && 'underline', style.strike && 'line-through'].filter(Boolean).join(' ')}` : '',
  ].filter(Boolean).join(';')
}

function sheetFormatAggregate(sheet, {left, top, right, bottom}) {
  const values = {}
  const keys = Object.keys(sheetFormatDefaults)
  for (let row = top; row <= bottom; row++) {
    for (let col = left; col <= right; col++) {
      const style = sheet.styles?.[sheetAddress([col, row])]
      for (const key of keys) {
        if (values[key] === null) continue
        const value = style?.[key] ?? sheetFormatDefaults[key]
        if (!Object.hasOwn(values, key)) values[key] = value
        else if (values[key] !== value) values[key] = null
      }
    }
  }
  return values
}

function sheetFormatHasDraft(target) {
  const {left, top, right, bottom} = target.bounds
  return [...sheetDrafts.values()].some(draft => {
    if (draft.sheet !== target.id) return false
    const [x, y] = parseSheetAddress(draft.cell)
    return x >= left && x <= right && y >= top && y <= bottom
  })
}

function paintSheetFormatDialog() {
  const target = sheetFormatTarget
  if (!target) return
  const form = $('#sheet-format-form'), {base, patch} = target
  const sheet = workbookSheets().find(item => item.id === target.id)
  const invalid = mode !== 'docs' || docsView !== 'sheets' || !sheet || sheetId !== target.id
  const stale = target.revision !== doc.revision
  const draft = sheetFormatHasDraft(target)
  const pending = sheetWorking || busy
  const value = key => patch[key] ?? base[key]
  $('#sheet-format-range').textContent = `${sheet?.name ?? target.name} · ${target.range}`
  for (const key of Object.keys(sheetFormatMarks)) {
    $('#sheet-format-' + key).setAttribute('aria-pressed', value(key) === null ? 'mixed' : String(value(key)))
  }
  for (const key of ['color','fill']) {
    const current = value(key)
    form.elements[key].value = sheetColor.test(current) ? current : key === 'fill' ? '#ffffff' : '#151a18'
    $('#sheet-format-' + key + '-state').textContent = current === null ? 'Mixed' : ''
    form.querySelector(`[data-sheet-auto="${key}"]`).setAttribute('aria-pressed', String(current === 'auto'))
  }
  form.elements.align.value = value('align') ?? ''
  const format = value('number_format') === 'general' && Object.hasOwn(patch, 'decimals') ? 'number' : value('number_format')
  form.elements.number_format.value = format ?? ''
  if (document.activeElement !== form.elements.decimals)
    form.elements.decimals.value = format === 'general' ? '' : value('decimals') ?? ''
  form.elements.decimals.placeholder = format === 'general' ? 'Auto' : value('decimals') === null ? 'Mixed' : ''
  $('#sheet-format-fields').disabled = invalid || pending || draft
  const message = target.message || (invalid ? 'The selected sheet is no longer available.'
    : draft ? 'Save or discard the pending cell edits in this range before formatting.'
      : stale ? 'The project changed. Review the saved formatting before applying.' : '')
  const status = $('#sheet-format-status')
  status.textContent = message
  status.hidden = !message
  $('#sheet-format-review').hidden = !stale || invalid || draft
  $('#sheet-format-review').disabled = pending
  $('#sheet-format-cancel').disabled = pending
  $('#sheet-format-apply').disabled = invalid || stale || draft || pending || !Object.keys(patch).length
  $('#sheet-format-clear').disabled = invalid || stale || draft || pending ||
    !Object.keys(sheetFormatDefaults).some(key => base[key] !== sheetFormatDefaults[key])
}

function openSheetFormat() {
  const sheet = currentSheet()
  if (!sheet || sheetWorking || busy || sheetFormatTarget) return
  const bounds = sheetBounds(), {left, top, right, bottom} = bounds
  if ((right - left + 1) * (bottom - top + 1) > sheetRangeLimit) {
    sheetMessage = 'Select up to 16,384 cells to format at once.'
    syncSheetEditor()
    return
  }
  sheetFormatTarget = {id: sheet.id, name: sheet.name, bounds, range: selectedSheetRange(), revision: doc.revision,
    base: sheetFormatAggregate(sheet, bounds), patch: {}, message: ''}
  paintSheetFormatDialog()
  $('#sheet-format-dialog').showModal()
}

async function saveSheetFormat(clear = false) {
  const target = sheetFormatTarget
  if (!target || sheetWorking || busy || target.revision !== doc.revision ||
    target.id !== currentSheet()?.id || sheetFormatHasDraft(target)) return
  if (!clear && !Object.keys(target.patch).length) return
  const change = {op:'format_range', sheet:target.id, range:target.range, ...(clear ? {clear:true} : target.patch)}
  if (await sheetEdit([change], target.revision)) $('#sheet-format-dialog').close()
  else {
    target.message = sheetMessage || 'Could not format this range.'
    paintSheetFormatDialog()
  }
}

function setupSheetFormat() {
  const dialog = $('#sheet-format-dialog'), form = $('#sheet-format-form')
  $('#sheet-format-open').addEventListener('click', openSheetFormat)
  $('#sheet-format-cancel').addEventListener('click', () => dialog.close())
  $('#sheet-format-clear').addEventListener('click', () => saveSheetFormat(true))
  form.addEventListener('submit', event => { event.preventDefault(); saveSheetFormat() })
  form.addEventListener('click', event => {
    const target = sheetFormatTarget
    const mark = event.target.closest('[data-sheet-mark]')?.dataset.sheetMark
    const auto = event.target.closest('[data-sheet-auto]')?.dataset.sheetAuto
    if (!target || !mark && !auto) return
    target.message = ''
    if (mark) target.patch[mark] = (target.patch[mark] ?? target.base[mark]) !== true
    else target.patch[auto] = 'auto'
    paintSheetFormatDialog()
  })
  form.addEventListener('input', ({target: field}) => {
    const target = sheetFormatTarget
    if (!target || field.name !== 'decimals' || !field.checkValidity()) return
    target.message = ''
    if (!field.value) delete target.patch.decimals
    else {
      target.patch.decimals = field.valueAsNumber
      if (target.patch.number_format === 'general') delete target.patch.number_format
    }
    paintSheetFormatDialog()
  })
  form.addEventListener('change', ({target: field}) => {
    const target = sheetFormatTarget
    if (!target || field.name === 'decimals' || !Object.hasOwn(sheetFormatDefaults, field.name)) return
    target.message = ''
    target.patch[field.name] = field.value
    if (field.name === 'number_format' && field.value === 'general') delete target.patch.decimals
    paintSheetFormatDialog()
  })
  $('#sheet-format-review').addEventListener('click', () => {
    const target = sheetFormatTarget, sheet = currentSheet()
    if (!target || sheet?.id !== target.id || busy || sheetWorking) return
    target.revision = doc.revision
    target.base = sheetFormatAggregate(sheet, target.bounds)
    target.message = 'Saved formatting refreshed. Your chosen changes are ready to apply.'
    paintSheetFormatDialog()
    $('#sheet-format-apply:not(:disabled)')?.focus()
  })
  dialog.addEventListener('cancel', event => { if (busy || sheetWorking) event.preventDefault() })
  dialog.addEventListener('close', () => {
    sheetFormatTarget = null
    if (mode === 'docs' && docsView === 'sheets') $('#sheet-format-open').focus({preventScroll:true})
  })
  dialog.addEventListener('keydown', event => event.stopPropagation())
}

function sheetStage() {
  return `<div id="sheets-stage" aria-label="Workbook" hidden>
    <div id="sheet-toolbar">
      <label for="sheet-address" class="sheet-sr">Cell or range address</label>
      <input id="sheet-address" value="A1" type="text" title="Enter a cell or range address" spellcheck="false" autocapitalize="characters">
      <label for="sheet-formula" class="sheet-fx" title="Cell input">ƒx<span class="sheet-sr">Cell input</span></label>
      <textarea id="sheet-formula" rows="1" placeholder="Enter a value or formula" title="Enter saves · For other sheets use =Source!A1 or ='Sales-2026'!A1" aria-describedby="sheet-formula-help" spellcheck="false" autocomplete="off"></textarea>
      <span id="sheet-formula-help" class="sheet-sr">Enter saves. Alt+Enter inserts a line break. Reference another sheet with =Source!A1. Underscores can be used directly. Put names with spaces or dashes in single quotes, as in ='Sales-2026'!A1.</span>
      <button type="button" id="sheet-commit" data-action="sheet-commit" title="Save cell (Enter)" aria-label="Save cell">${icon('check')}<span>Apply</span></button>
      <button type="button" id="sheet-format-open" aria-label="Format selected cells" aria-haspopup="dialog" title="Format selected cells (Ctrl or ⌘ Shift F)">${icon('type')}<span>Format</span></button>
      <button type="button" id="sheet-open-paste" data-action="sheet-paste" title="Paste cells" aria-label="Paste cells">${icon('clipboard')}</button>
    </div>
    <div id="sheet-notice" hidden>
      <p id="sheet-message" role="status"></p>
      <button type="button" id="sheet-review" data-action="sheet-review" hidden>Use current revision</button>
      <button type="button" id="sheet-discard" data-action="sheet-discard" hidden>Discard draft</button>
    </div>
    <details id="sheet-recovery" hidden>
      <summary>Drafts from removed sheets</summary>
      <label class="sheet-sr" for="sheet-recovery-input">Unsaved cell inputs from removed sheets</label>
      <textarea id="sheet-recovery-input" readonly rows="3"></textarea>
      <button type="button" data-action="sheet-discard-removed">Discard these drafts</button>
    </details>
    <div id="sheet-empty" hidden>
      <div>${icon('grid-2x2')}<h2>Start a worksheet</h2>
      <p>Enter values, formulas, or paste a range from another sheet.</p>
      <div class="sheet-empty-actions">
        <button type="button" class="cta" data-action="sheet-add">${icon('plus')}New sheet</button>
        <button type="button" data-action="sheet-attach">${icon('plus')}Add from file…</button>
        <button type="button" data-action="sheet-open-delimited">${icon('folder-open')}Open as new project…</button>
      </div></div>
    </div>
    <div id="sheet-grid" role="grid" aria-label="Worksheet cells" aria-rowcount="${sheetRows + 1}" aria-colcount="${sheetColumns + 1}"
      aria-multiselectable="true" tabindex="0">
      <div id="sheet-plane" role="presentation" style="width:${sheetRowHead + sheetColumns * sheetCellWidth}px;height:${(sheetRows + 1) * sheetCellHeight}px">
        <div id="sheet-cells" role="presentation"></div>
        <div id="sheet-rows" role="presentation"></div>
        <div id="sheet-columns" role="row" aria-rowindex="1"></div>
        <div class="sheet-corner" aria-hidden="true"></div>
      </div>
    </div>
    <footer id="sheet-footer">
      <div id="sheet-tabs" role="group" aria-label="Worksheets"></div>
      <div id="sheet-actions" role="group" aria-label="Manage sheets">
        <button type="button" data-action="sheet-add" aria-label="Add sheet" title="Add sheet">${icon('plus')}</button>
        <button type="button" data-action="sheet-rename" aria-label="Rename sheet" title="Rename sheet">${icon('pencil')}</button>
        <button type="button" data-action="sheet-remove" aria-label="Remove sheet" title="Remove sheet">${icon('trash-2')}</button>
      </div>
    </footer>
  </div>
  ${sheetFormatDialog()}
  <dialog id="sheet-dialog" aria-labelledby="sheet-dialog-heading">
    <form id="sheet-dialog-form">
      <h2 id="sheet-dialog-heading">New sheet</h2>
      <label id="sheet-dialog-label">Sheet name<input id="sheet-dialog-name" name="name" type="text" required autofocus></label>
      <p id="sheet-dialog-copy" hidden></p>
      <p id="sheet-dialog-error" role="alert" hidden></p>
      <div class="sheet-dialog-actions">
        <button id="sheet-dialog-save" type="submit" class="cta">Create sheet</button>
        <button type="button" data-action="sheet-cancel">Cancel</button>
      </div>
    </form>
  </dialog>
  <dialog id="sheet-paste-dialog" aria-labelledby="sheet-paste-heading">
    <form id="sheet-paste-form">
      <h2 id="sheet-paste-heading">Paste cells</h2>
      <p id="sheet-paste-caption"></p>
      <label for="sheet-clipboard-input" class="sheet-sr">Tab-separated cells</label>
      <textarea id="sheet-clipboard-input" rows="5" autofocus spellcheck="false" placeholder="Paste tab-separated cells"></textarea>
      <p id="sheet-paste-error" role="alert" hidden></p>
      <div class="sheet-dialog-actions">
        <button type="button" data-action="sheet-paste-cancel">Cancel</button>
        <button type="button" id="sheet-paste-review" data-action="sheet-paste-review" hidden>Use current revision</button>
        <button type="submit" class="cta">Paste cells</button>
      </div>
    </form>
  </dialog>`
}

function syncSheetsWorkspace() {
  const inSheets = mode === 'docs' && docsView === 'sheets', inSlides=mode==='docs' && docsView==='slides'
  $('#editor').dataset.docsView = docsView
  $('#document-editor').hidden = inSheets || inSlides
  $('#slides-stage').hidden = !inSlides
  if (!inSlides) closeSlidesExport()
  $('#sheets-stage').hidden = !inSheets
  $('#docs-export').hidden = mode !== 'docs' || inSheets || inSlides
  $('#sheet-file-tools').hidden = !inSheets || !doc || !currentSheet()
  syncSheetExport()
  syncSheetAttachment()
  syncMerge()
  $('.bar [data-action=panel]').hidden = inSheets || inSlides
  for (const view of ['document', 'sheets', 'slides']) {
    $(`[data-action="docs-view:${view}"]`).setAttribute('aria-pressed', String(view === docsView))
  }
}

function changeDocsView(next, method = 'pushState') {
  if (mode !== 'docs' || !['document', 'sheets', 'slides'].includes(next)) return
  if (next !== 'sheets') closeSheetExport()
  if (next !== 'document') {
    docsDownload?.abort()
    if ($('#docs-export-menu').matches(':popover-open')) $('#docs-export-menu').hidePopover()
  }
  docsView = next
  syncSheetsWorkspace()
  panels()
  if (docsView === 'sheets') revealSheetCell()
  updateRoute(method)
}

function sheetCellDisplay(cell, formatted = true) {
  if (cell?.error) return cell.error
  if (typeof cell?.value === 'boolean') return cell.value ? 'TRUE' : 'FALSE'
  return (formatted ? cell?.display : undefined) ?? cell?.value ?? ''
}

function renderSheetGrid() {
  sheetGridFrame = 0
  const sheet = currentSheet(), grid = $('#sheet-grid')
  if (mode !== 'docs' || docsView !== 'sheets' || !sheet || grid.hidden) return
  const {scrollTop, scrollLeft, clientWidth, clientHeight} = grid
  const firstRow = Math.max(0, Math.floor(scrollTop / sheetCellHeight) - 1)
  const lastRow = Math.min(sheetRows - 1, Math.ceil((scrollTop + clientHeight) / sheetCellHeight))
  const firstCol = Math.max(0, Math.floor(scrollLeft / sheetCellWidth) - 1)
  const lastCol = Math.min(sheetColumns - 1, Math.ceil((scrollLeft + clientWidth) / sheetCellWidth))
  const {left, top, right, bottom} = sheetBounds()
  const heading = []
  for (let col = firstCol; col <= lastCol; col++) {
    heading.push(`<div class="sheet-col-head ${col >= left && col <= right ? 'sheet-head-selected' : ''}" role="columnheader"
      aria-colindex="${col + 2}" style="left:${sheetRowHead + col * sheetCellWidth}px">${sheetColumnName(col)}</div>`)
  }
  $('#sheet-columns').innerHTML = heading.join('')
  const rows = [], labels = []
  for (let row = firstRow; row <= lastRow; row++) {
    const y = (row + 1) * sheetCellHeight
    labels.push(`<div class="sheet-row-head ${row >= top && row <= bottom ? 'sheet-head-selected' : ''}" aria-hidden="true"
      style="top:${y}px">${row + 1}</div>`)
    const cells = []
    for (let col = firstCol; col <= lastCol; col++) {
      const address = sheetAddress([col, row]), cell = sheetCell(sheet, address)
      const selected = col >= left && col <= right && row >= top && row <= bottom
      const active = col === sheetActive[0] && row === sheetActive[1]
      const draft = sheetDrafts.has(sheetDraftKey(sheet.id, address))
      const style = sheet.styles?.[address]
      const styled = sheetStyleDisplay(style)
      const display = escape(sheetCellDisplay(cell))
      const title = cell?.spill_from ? `Spilled from ${cell.spill_from}` : cell?.spill_range ? `Spills into ${cell.spill_range}` : ''
      cells.push(`<div class="sheet-cell${selected ? ' sheet-selected' : ''}${active ? ' sheet-active' : ''}${draft ? ' sheet-dirty' : ''}${cell?.error ? ' sheet-error' : ''}${sheetColor.test(style?.fill) ? ' sheet-custom-fill' : ''}
        ${typeof cell?.value === 'number' ? ' sheet-number' : ''}" id="sheet-cell-${address}" data-cell="${address}"
        role="gridcell" aria-colindex="${col + 2}" aria-selected="${selected}" aria-label="${address}${display ? ' ' + display : ''}"
        ${title ? `title="${escape(title)}"` : ''} style="left:${sheetRowHead + col * sheetCellWidth}px;${styled}">${display}${cell?.spill_from || cell?.spill_range ? '<i class="sheet-spill" aria-hidden="true"></i>' : ''}</div>`)
    }
    rows.push(`<div class="sheet-data-row" role="row" aria-rowindex="${row + 2}" style="top:${y}px">${cells.join('')}</div>`)
  }
  $('#sheet-rows').innerHTML = labels.join('')
  $('#sheet-cells').innerHTML = rows.join('')
  const active = `sheet-cell-${sheetAddress(sheetActive)}`
  if (document.getElementById(active)) grid.setAttribute('aria-activedescendant', active)
  else grid.removeAttribute('aria-activedescendant')
}

function queueSheetGrid() {
  if (!sheetGridFrame) sheetGridFrame = requestAnimationFrame(renderSheetGrid)
}

function revealSheetCell() {
  const grid = $('#sheet-grid')
  const [column, row] = sheetActive
  const x = sheetRowHead + column * sheetCellWidth, y = (row + 1) * sheetCellHeight
  if (x < grid.scrollLeft + sheetRowHead) grid.scrollLeft = x - sheetRowHead
  else if (x + sheetCellWidth > grid.scrollLeft + grid.clientWidth) grid.scrollLeft = x + sheetCellWidth - grid.clientWidth
  if (y < grid.scrollTop + sheetCellHeight) grid.scrollTop = y - sheetCellHeight
  else if (y + sheetCellHeight > grid.scrollTop + grid.clientHeight) grid.scrollTop = y + sheetCellHeight - grid.clientHeight
}

function syncSheetEditor() {
  const sheet = currentSheet()
  const address = sheetAddress(sheetActive), cell = sheetCell(sheet, address), draft = selectedSheetDraft()
  const formula = $('#sheet-formula'), addressBox = $('#sheet-address')
  if (addressBox !== document.activeElement) addressBox.value = selectedSheetRange()
  const raw = draft?.input ?? cell?.input ?? ''
  if (formula.value !== raw) formula.value = raw
  formula.placeholder = cell?.spill_from ? `Spill from ${cell.spill_from}` : 'Enter a value or formula'
  formula.readOnly = sheetWorking
  addressBox.readOnly = sheetWorking
  const stale = draft && draft.revision !== doc.revision
  const info = stale ? `Project changed. Saved input: ${cell?.input ?? '(blank)'}`
    : draft ? 'Unsaved cell edit' : cell?.spill_from ? `Spill from ${cell.spill_from}. Entering a value here can block it.`
      : cell?.spill_range ? `Formula spills into ${cell.spill_range}.` : ''
  const message = sheetMessage || info
  $('#sheet-notice').hidden = !message && !draft
  $('#sheet-message').textContent = message
  $('#sheet-review').hidden = !stale
  $('#sheet-discard').hidden = !draft
  $('#sheet-review').disabled = $('#sheet-discard').disabled = sheetWorking
  $('#sheet-commit').disabled = !draft || Boolean(stale) || sheetWorking
  $('#sheet-open-paste').disabled = $('#sheet-format-open').disabled = sheetWorking
}

function renderSheets() {
  const all = workbookSheets()
  const known = new Set(all.map(sheet => sheet.id))
  const removed = [...sheetDrafts.values()].filter(draft => !known.has(draft.sheet))
  const recovery = $('#sheet-recovery'), recoveryInput = $('#sheet-recovery-input')
  recovery.hidden = !removed.length
  if (removed.length) {
    const lines = removed.map(draft => [draft.sheet, draft.cell, draft.input].map(sheetTsvCell).join('\t')).join('\n')
    if (recoveryInput.value !== lines) recoveryInput.value = lines
  }
  const grid = $('#sheet-grid')
  const previous = grid.dataset.sheetId
  let sheet = currentSheet()
  if (!sheet && all.length) {
    sheet = all[0]
    sheetId = sheet.id
  }
  if (!sheet) sheetId = ''
  const changed = previous !== sheetId
  if (changed && sheet) {
    const remembered = sheetPositions.get(sheetId)
    sheetActive = remembered?.active ?? sheetActive
    sheetAnchor = remembered?.anchor ?? sheetActive
  }
  grid.dataset.sheetId = sheetId
  $('#sheet-grid').hidden = $('#sheet-toolbar').hidden = $('#sheet-footer').hidden = !sheet
  $('#sheet-empty').hidden = Boolean(sheet)
  $('#sheet-file-tools').hidden = !sheet
  syncSheetExport()
  syncSheetAttachment()
  const tablist = $('#sheet-tabs')
  const tabs = all.map(item => `<button type="button" data-action="sheet-select:${escape(item.id)}"
    aria-pressed="${item.id === sheetId}" title="${escape(item.name)}">${escape(item.name)}</button>`).join('')
  if (tablist.dataset.tabs !== tabs) {
    const focused = document.activeElement?.closest('#sheet-tabs [data-action]')
    tablist.dataset.tabs = tablist.innerHTML = tabs
    if (focused) tablist.querySelector(`[data-action="${CSS.escape(focused.dataset.action)}"]`)?.focus({preventScroll: true})
  }
  $('#sheet-actions [data-action=sheet-add]').disabled = all.length >= 16 || sheetWorking
  for (const action of ['rename', 'remove']) $('#sheet-actions [data-action=sheet-' + action + ']').disabled = !sheet || sheetWorking
  if (sheet) {
    syncSheetEditor()
    if (changed) revealSheetCell()
    queueSheetGrid()
  } else $('#sheet-notice').hidden = true
  paintSheetFormatDialog()
}

function switchSheet(id) {
  if (sheetWorking || !workbookSheets().some(sheet => sheet.id === id)) return
  if (id !== sheetId) closeSheetExport()
  sheetPositions.set(sheetId, {active: sheetActive, anchor: sheetAnchor})
  sheetId = id
  const position = sheetPositions.get(id)
  sheetActive = position?.active ?? [0, 0]
  sheetAnchor = position?.anchor ?? sheetActive
  sheetMessage = ''
  renderSheets()
  revealSheetCell()
  updateRoute('pushState')
  $('#sheet-grid').focus({preventScroll: true})
}

function chooseSheetCell(cell, extend = false, focus = false) {
  sheetActive = cell
  if (!extend) sheetAnchor = cell
  sheetMessage = ''
  sheetPositions.set(sheetId, {active: sheetActive, anchor: sheetAnchor})
  syncSheetEditor()
  revealSheetCell()
  queueSheetGrid()
  updateRoute()
  if (focus) $('#sheet-grid').focus({preventScroll: true})
}

function moveSheetCell(dx, dy, extend) {
  chooseSheetCell([Math.min(sheetColumns - 1, Math.max(0, sheetActive[0] + dx)),
    Math.min(sheetRows - 1, Math.max(0, sheetActive[1] + dy))], extend, true)
}

function writeSheetDraft(input) {
  const address = sheetAddress(sheetActive), key = sheetDraftKey(sheetId, address)
  const original = sheetCell(currentSheet(), address)?.input ?? ''
  const draft = sheetDrafts.get(key) ?? {sheet: sheetId, cell: address, revision: doc.revision}
  draft.input = input
  if (draft.revision === doc.revision && input === original) sheetDrafts.delete(key)
  else sheetDrafts.set(key, draft)
  sheetMessage = ''
  syncSheetEditor()
  queueSheetGrid()
}

async function sheetEdit(changes, revision) {
  if (mode !== 'docs' || docsView !== 'sheets' || sheetWorking || busy) return false
  sheetWorking = true
  sheetMessage = ''
  renderSheets()
  try {
    return await apply(changes, revision, message => { sheetMessage = message; say(message) })
  } finally {
    sheetWorking = false
    if (mode === 'docs' && docsView === 'sheets') renderSheets()
  }
}

async function commitSheetInput(dx = 0, dy = 0) {
  if (sheetWorking || busy || !currentSheet()) return
  const draft = selectedSheetDraft()
  if (draft) {
    if (draft.revision !== doc.revision) { syncSheetEditor(); return }
    if (textBytes(draft.input) > sheetInputLimit) {
      sheetMessage = 'Cell input can be up to 4,096 bytes.'
      syncSheetEditor()
      return
    }
    const change = {op: 'set_cell', sheet: draft.sheet, cell: draft.cell, input: draft.input}
    if (!await sheetEdit([change], draft.revision)) return
    sheetDrafts.delete(sheetDraftKey(draft.sheet, draft.cell))
  }
  if (mode !== 'docs' || docsView !== 'sheets') return
  if (dx || dy) moveSheetCell(dx, dy)
  else { renderSheets(); $('#sheet-grid').focus({preventScroll: true}) }
}

function clearSheetDrafts(id, range) {
  for (const [key, draft] of sheetDrafts) {
    if (draft.sheet !== id) continue
    const [x, y] = parseSheetAddress(draft.cell)
    if (!range || x >= range.left && x <= range.right && y >= range.top && y <= range.bottom) sheetDrafts.delete(key)
  }
}

async function clearSheetRange() {
  const range = sheetBounds()
  if ((range.right - range.left + 1) * (range.bottom - range.top + 1) > sheetRangeLimit) {
    sheetMessage = 'Select up to 16,384 cells to clear at once.'
    syncSheetEditor()
    return
  }
  const id = sheetId
  if (await sheetEdit([{op: 'clear_range', sheet: id, range: selectedSheetRange()}], doc.revision)) {
    clearSheetDrafts(id, range)
    renderSheets()
  }
}

function parseSheetTsv(text) {
  const rows = []
  let row = [], cell = '', quoted = false
  function endCell() {
    if (textBytes(cell) > sheetInputLimit) throw Error('A pasted cell exceeds 4,096 bytes.')
    row.push(cell)
    if (row.length > sheetColumns) throw Error('The pasted range extends past column IV.')
    cell = ''
  }
  for (let i = 0; i < text.length; i++) {
    const char = text[i]
    if (quoted) {
      if (char === '"' && text[i + 1] === '"') { cell += '"'; i++ }
      else if (char === '"') quoted = false
      else cell += char
    } else if (char === '"' && !cell) quoted = true
    else if (char === '\t') endCell()
    else if (char === '\r' || char === '\n') {
      if (char === '\r' && text[i + 1] === '\n') i++
      endCell()
      rows.push(row)
      if (rows.length > sheetRangeLimit) throw Error('Paste up to 16,384 cells at once.')
      row = []
      if (i === text.length - 1) return rows
    } else cell += char
  }
  if (quoted) throw Error('A quoted cell in the clipboard has no closing quote.')
  endCell()
  rows.push(row)
  return rows
}

async function pasteSheetCells(event) {
  if (!currentSheet() || sheetWorking || busy || !event.clipboardData) return
  const text = event.clipboardData.getData('text/plain')
  if (!text) return
  event.preventDefault()
  await applySheetTsv(text, {sheet: sheetId, cell: sheetActive, revision: doc.revision})
}

async function applySheetTsv(text, target) {
  try {
    if (!text) throw Error('Paste tab-separated text first.')
    if (textBytes(text) > 32 * 1024 * 1024) throw Error('Clipboard text exceeds 32 MiB.')
    const values = parseSheetTsv(text)
    const width = values.reduce((max, row) => Math.max(max, row.length), 0)
    const [left, top] = target.cell, right = left + width - 1, bottom = top + values.length - 1
    if (right >= sheetColumns || bottom >= sheetRows) throw Error('The pasted range extends beyond IV65536.')
    if (width * values.length > sheetRangeLimit) throw Error('Paste up to 16,384 cells at once.')
    if (values.some(row => row.length !== width)) throw Error('Paste a rectangular range with the same number of cells on every row.')
    const {sheet: id, revision} = target
    const start = sheetAddress(target.cell)
    if (await sheetEdit([{op: 'set_range', sheet: id, start, values}], revision)) {
      clearSheetDrafts(id, {left, top, right, bottom})
      if (id === sheetId && mode === 'docs' && docsView === 'sheets') {
        sheetAnchor = target.cell
        chooseSheetCell([right, bottom], true)
      }
      return true
    }
  } catch (error) {
    sheetMessage = error.message
    syncSheetEditor()
  }
  return false
}

function openSheetPaste() {
  const sheet = currentSheet()
  if (!sheet || sheetWorking || busy) return
  sheetPasteTarget = {sheet: sheet.id, cell: sheetActive, revision: doc.revision}
  $('#sheet-paste-caption').textContent = `Pasted cells replace data starting at ${sheetAddress(sheetActive)} in ${sheet.name}.`
  $('#sheet-clipboard-input').value = ''
  $('#sheet-paste-error').hidden = $('#sheet-paste-review').hidden = true
  $('#sheet-paste-dialog').showModal()
}

async function submitSheetPaste(event) {
  event.preventDefault()
  if (!sheetPasteTarget || sheetWorking || busy) return
  const target = sheetPasteTarget, error = $('#sheet-paste-error')
  if (target.revision !== doc.revision) {
    error.textContent = 'The sheet changed. Review before replacing the range.'
    error.hidden = false
    $('#sheet-paste-review').hidden = target.sheet !== sheetId
    return
  }
  const button = event.submitter
  button.disabled = true
  const saved = await applySheetTsv($('#sheet-clipboard-input').value, target)
  button.disabled = false
  if (saved) {
    $('#sheet-paste-dialog').close()
    $('#sheet-grid').focus({preventScroll: true})
  } else {
    error.textContent = sheetMessage || 'Could not paste these cells.'
    error.hidden = false
  }
}

function sheetTsvCell(value) {
  const text = String(value ?? '')
  return /[\t\r\n"]/.test(text) ? '"' + text.replaceAll('"', '""') + '"' : text
}

function copySheetCells(event) {
  const sheet = currentSheet()
  if (!sheet || !event.clipboardData) return
  event.preventDefault()
  const {left, top, right, bottom} = sheetBounds()
  if ((right - left + 1) * (bottom - top + 1) > sheetRangeLimit) {
    sheetMessage = 'Select up to 16,384 cells to copy at once.'
    syncSheetEditor()
    return
  }
  const lines = []
  for (let row = top; row <= bottom; row++) {
    const items = []
    for (let col = left; col <= right; col++) {
      const cell = sheetCell(sheet, sheetAddress([col, row]))
      items.push(sheetTsvCell(cell?.input ?? sheetCellDisplay(cell, false)))
    }
    lines.push(items.join('\t'))
  }
  event.clipboardData.setData('text/plain', lines.join('\n'))
}

function sheetGridKey(event) {
  if (!currentSheet() || event.isComposing || event.keyCode === 229) return
  const {key} = event
  const delta = {ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1],
    PageUp: [0, -20], PageDown: [0, 20]}[key]
  if ((event.ctrlKey || event.metaKey) && event.shiftKey && !event.altKey && key.toLowerCase() === 'f') {
    event.preventDefault()
    event.stopPropagation()
    openSheetFormat()
    return
  }
  if (event.ctrlKey || event.metaKey || event.altKey) return
  if (delta) {
    event.preventDefault()
    moveSheetCell(...delta, event.shiftKey)
  } else if (key === 'Enter' || key === 'F2') {
    event.preventDefault()
    const input = $('#sheet-formula')
    input.focus({preventScroll: true})
    if (key === 'Enter') input.select()
    else input.setSelectionRange(input.value.length, input.value.length)
  } else if (key === 'Tab' && !event.shiftKey) {
    // Tab leaves the grid for sheet controls. Enter, then Tab advances a cell.
    return
  } else if (key === 'Escape') {
    event.preventDefault()
    sheetAction('sheet-discard')
  } else if (key === 'Delete' || key === 'Backspace') {
    event.preventDefault()
    clearSheetRange()
  } else if ([...key].length === 1) {
    event.preventDefault()
    writeSheetDraft(key)
    $('#sheet-formula').focus({preventScroll: true})
    $('#sheet-formula').setSelectionRange(key.length, key.length)
  } else return
  event.stopPropagation()
}

function openSheetDialog(action) {
  if (busy || sheetWorking) return
  const sheet = currentSheet(), dialog = $('#sheet-dialog'), form = $('#sheet-dialog-form')
  if (action !== 'add' && !sheet || action === 'add' && workbookSheets().length >= 16) return
  const removing = action === 'remove'
  const names = new Set(workbookSheets().map(item => item.name.trim().toLowerCase()))
  let index = 1
  while (names.has('sheet ' + index)) index++
  const name = action === 'add' ? `Sheet ${index}` : sheet.name
  sheetDialogTarget = {action, id: sheet?.id, revision: doc.revision}
  $('#sheet-dialog-heading').textContent = action === 'add' ? 'New sheet' : removing ? 'Remove sheet?' : 'Rename sheet'
  $('#sheet-dialog-label').hidden = removing
  $('#sheet-dialog-name').disabled = removing
  $('#sheet-dialog-name').value = name
  $('#sheet-dialog-copy').hidden = !removing
  const hasDraft = [...sheetDrafts.values()].some(draft => draft.sheet === sheet?.id)
  $('#sheet-dialog-copy').textContent = removing
    ? `Remove “${name}” and its cells? Undo restores saved cells.${hasDraft ? ' This also discards its unsaved drafts.' : ''}` : ''
  $('#sheet-dialog-error').hidden = true
  $('#sheet-dialog-save').textContent = action === 'add' ? 'Create sheet' : removing ? 'Remove sheet' : 'Save name'
  dialog.showModal()
  if (!removing) form.elements.name.select()
  else dialog.querySelector('[data-action=sheet-cancel]').focus()
}

async function submitSheetDialog(event) {
  event.preventDefault()
  if (!sheetDialogTarget || sheetWorking || busy) return
  const dialog = $('#sheet-dialog'), {action, id, revision} = sheetDialogTarget
  const error = $('#sheet-dialog-error')
  if (revision !== doc.revision) {
    error.textContent = 'The project changed. Close and reopen this dialog to review the current sheets.'
    error.hidden = false
    return
  }
  const name = event.currentTarget.elements.name.value.trim()
  if (action !== 'remove' && !name) { error.textContent = 'Enter a sheet name.'; error.hidden = false; return }
  let target = id
  if (action === 'add') {
    let i = 1
    while (workbookSheets().some(item => item.id === 'sheet-' + i)) i++
    target = 'sheet-' + i
  }
  const save = $('#sheet-dialog-save')
  save.disabled = true
  const success = await sheetEdit([{op: action + '_sheet', id: target, ...(action !== 'remove' ? {name} : {})}], revision)
  save.disabled = false
  if (!success) { error.textContent = sheetMessage || 'Could not save this sheet.'; error.hidden = false; return }
  if (action === 'remove') {
    clearSheetDrafts(target)
    sheetPositions.delete(target)
    renderSheets()
    updateRoute()
  } else switchSheet(target)
  dialog.close()
  if (!currentSheet()) $('#sheet-empty button').focus()
  else $('#sheet-grid').focus({preventScroll: true})
}

function sheetAction(action, value) {
  if (mode !== 'docs' || docsView !== 'sheets') return
  if (action === 'sheet-select') switchSheet(value)
  else if (action === 'sheet-export') exportSheet(value)
  else if (action === 'sheet-add' || action === 'sheet-rename' || action === 'sheet-remove') openSheetDialog(action.slice(6))
  else if (action === 'sheet-cancel' && !sheetWorking) $('#sheet-dialog').close()
  else if (action === 'sheet-commit') commitSheetInput()
  else if (action === 'sheet-paste') openSheetPaste()
  else if (action === 'sheet-paste-cancel' && !sheetWorking) $('#sheet-paste-dialog').close()
  else if (action === 'sheet-paste-review' && !sheetWorking && sheetPasteTarget?.sheet === sheetId) {
    sheetPasteTarget.revision = doc.revision
    $('#sheet-paste-error').hidden = $('#sheet-paste-review').hidden = true
    $('#sheet-clipboard-input').focus({preventScroll: true})
  }
  else if (action === 'sheet-discard-removed' && !sheetWorking) {
    const ids = new Set(workbookSheets().map(sheet => sheet.id))
    for (const [key, draft] of sheetDrafts) if (!ids.has(draft.sheet)) sheetDrafts.delete(key)
    renderSheets()
  }
  else if (action === 'sheet-discard' && !sheetWorking) {
    const draft = selectedSheetDraft()
    if (draft) {
      sheetDrafts.delete(sheetDraftKey(draft.sheet, draft.cell))
      sheetMessage = ''
      renderSheets()
    } else chooseSheetCell(sheetActive)
    $('#sheet-grid').focus({preventScroll: true})
  } else if (action === 'sheet-review' && !sheetWorking) {
    const draft = selectedSheetDraft()
    if (draft) {
      draft.revision = doc.revision
      sheetMessage = ''
      syncSheetEditor()
      $('#sheet-formula').focus({preventScroll: true})
    }
  }
}

function setupSheets() {
  setupSheetFormat()
  const grid = $('#sheet-grid'), formula = $('#sheet-formula'), address = $('#sheet-address')
  grid.addEventListener('scroll', queueSheetGrid, {passive: true})
  let viewport
  new ResizeObserver(() => {
    const {clientWidth: width, clientHeight: height, scrollLeft, scrollTop} = grid
    if (mode !== 'docs' || docsView !== 'sheets' || !width || !height) { viewport = null; return }
    const [column, row] = sheetActive
    const x = sheetRowHead + column * sheetCellWidth, y = (row + 1) * sheetCellHeight
    const wasVisible = !viewport || (x >= scrollLeft + sheetRowHead &&
      x + sheetCellWidth <= scrollLeft + viewport.width && y >= scrollTop + sheetCellHeight &&
      y + sheetCellHeight <= scrollTop + viewport.height)
    viewport = {width, height}
    if (wasVisible) revealSheetCell()
    queueSheetGrid()
  }).observe(grid)
  let rangeDrag, ignoreClick = false
  grid.addEventListener('pointerdown', event => {
    const cell = event.target.closest('[data-cell]')
    if (!cell || sheetWorking || event.pointerType !== 'mouse' || event.button !== 0 || event.shiftKey) return
    rangeDrag = {pointer: event.pointerId, sheet: sheetId, start: parseSheetAddress(cell.dataset.cell),
      x: event.clientX, y: event.clientY}
  })
  grid.addEventListener('pointermove', event => {
    const gesture = rangeDrag
    if (!gesture || gesture.pointer !== event.pointerId || gesture.sheet !== sheetId || !event.buttons) return
    if (!gesture.active) {
      if (Math.hypot(event.clientX - gesture.x, event.clientY - gesture.y) < 4) return
      gesture.active = true
      grid.setPointerCapture(event.pointerId)
      chooseSheetCell(gesture.start, false, true)
    }
    const cell = document.elementFromPoint(event.clientX, event.clientY)?.closest('[data-cell]')
    if (!cell || !grid.contains(cell)) return
    const address = parseSheetAddress(cell.dataset.cell)
    if (!sameCell(address, sheetActive)) chooseSheetCell(address, true)
  })
  const finishDrag = event => {
    if (rangeDrag?.pointer !== event.pointerId) return
    if (rangeDrag.active) {
      ignoreClick = true
      setTimeout(() => { ignoreClick = false }, 0)
    }
    rangeDrag = null
  }
  for (const type of ['pointerup', 'pointercancel', 'lostpointercapture']) grid.addEventListener(type, finishDrag)
  grid.addEventListener('click', event => {
    if (ignoreClick) { ignoreClick = false; return }
    const cell = event.target.closest('[data-cell]')
    if (cell && !sheetWorking) chooseSheetCell(parseSheetAddress(cell.dataset.cell), event.shiftKey, true)
  })
  grid.addEventListener('dblclick', event => {
    if (event.target.closest('[data-cell]') && !sheetWorking) { formula.focus(); formula.select() }
  })
  grid.addEventListener('keydown', sheetGridKey)
  grid.addEventListener('copy', copySheetCells)
  grid.addEventListener('paste', pasteSheetCells)
  formula.addEventListener('input', () => writeSheetDraft(formula.value))
  formula.addEventListener('keydown', event => {
    if (event.isComposing) return
    if (event.key === 'Enter' && event.altKey && !formula.readOnly) {
      event.preventDefault()
      formula.setRangeText('\n', formula.selectionStart, formula.selectionEnd, 'end')
      writeSheetDraft(formula.value)
      return
    }
    if (event.key === 'Enter' || event.key === 'Tab') {
      event.preventDefault()
      const delta = event.shiftKey ? -1 : 1
      if (event.key === 'Enter') commitSheetInput(0, delta)
      else if (selectedSheetDraft()) commitSheetInput(delta, 0)
      else moveSheetCell(delta, 0)
    } else if (event.key === 'Escape') {
      event.preventDefault()
      sheetAction('sheet-discard')
    }
  })
  address.addEventListener('keydown', event => {
    if (event.key === 'Escape') {
      address.value = selectedSheetRange()
      grid.focus({preventScroll: true})
    } else if (event.key === 'Enter' && !sheetWorking) {
      event.preventDefault()
      const parts = address.value.split(':').map(parseSheetAddress)
      if (parts.length > 2 || parts.some(part => !part)) {
        sheetMessage = 'Enter a cell or range between A1 and IV65536.'
        syncSheetEditor()
        return
      }
      chooseSheetCell(parts[0], false)
      if (parts[1]) chooseSheetCell(parts[1], true)
      address.value = selectedSheetRange()
      grid.focus({preventScroll: true})
    }
  })
  $('#sheet-dialog').addEventListener('cancel', event => { if (sheetWorking) event.preventDefault() })
  $('#sheet-dialog-form').addEventListener('submit', submitSheetDialog)
  $('#sheet-paste-dialog').addEventListener('cancel', event => { if (sheetWorking) event.preventDefault() })
  $('#sheet-paste-form').addEventListener('submit', submitSheetPaste)
  window.addEventListener('beforeunload', event => {
    if (sheetDrafts.size || sheetFormatTarget && Object.keys(sheetFormatTarget.patch).length) {
      event.preventDefault()
      event.returnValue = ''
    }
  })
}

let mergeOpen = false, mergeSheet = '', mergePreview, mergePaintedPreview, mergeRead, mergeDownload
let mergeError = '', mergeNotice = '', mergeSheetOptions = '', mergeFieldOptions = ''

function docsMergePanel() {
  return `<aside id="merge-panel" aria-labelledby="merge-heading" hidden>
    <header class="merge-header">
      <div><h2 id="merge-heading">Mail merge</h2><p>Make a letter for each row in a worksheet.</p></div>
      <button type="button" data-action="merge-toggle" aria-label="Close mail merge">${icon('x')}</button>
    </header>
    <div class="merge-scroll">
      <div class="merge-source" id="merge-source">
        <label for="merge-sheet">Recipient sheet</label>
        <select id="merge-sheet"></select>
        <p>Use the first nonblank row for field names.</p>
        <button type="button" data-action="sheet-attach:recipients">${icon('plus')}Add recipients from file…</button>
      </div>
      <div id="merge-no-source" class="merge-empty" hidden>
        <p>Add a sheet with column headers and one row per recipient.</p>
        <button type="button" data-action="docs-view:sheets">${icon('grid-2x2')}Go to Sheets</button>
        <button type="button" data-action="sheet-attach:recipients">${icon('plus')}Add recipients from file…</button>
      </div>
      <p id="merge-status" role="status"></p>
      <p id="merge-error" role="alert" hidden></p>
      <button type="button" id="merge-refresh" data-action="merge-refresh" hidden>Refresh saved preview</button>
      <div id="merge-template-empty" class="merge-empty" hidden>
        <p>Add a paragraph to start your letter template.</p>
        <button type="button" id="merge-add-paragraph" data-action="docs-add">${icon('plus')}Add paragraph</button>
      </div>
      <div id="merge-field-tools" hidden>
        <label for="merge-field">Template field</label>
        <div class="merge-row"><select id="merge-field"></select>
        <button type="button" data-action="merge-insert">Insert field</button></div>
        <p id="merge-field-hint"></p>
      </div>
      <div id="merge-letter" hidden>
        <div class="merge-preview-heading"><h3>Saved letter preview</h3><small id="merge-total"></small></div>
        <div class="merge-row merge-recipient">
          <button type="button" data-action="merge-prev" aria-label="Previous recipient">${icon('chevron-left')}</button>
          <label for="merge-record">Recipient</label>
          <input id="merge-record" type="number" min="1" step="1" value="1">
          <button type="button" data-action="merge-next" aria-label="Next recipient">${icon('chevron-right')}</button>
        </div>
        <article id="merge-paper" aria-label="Merged letter"></article>
      </div>
      <form id="merge-export-form" hidden>
        <h3>Download letters</h3>
        <div class="merge-export-fields">
          <label for="merge-format">Format<select id="merge-format"><option value="docx">DOCX</option><option value="txt">Plain text</option><option value="md">Markdown</option></select></label>
          <label for="merge-scope">Recipients<select id="merge-scope"><option value="all">All</option><option value="current">Current</option><option value="range">Range</option></select></label>
        </div>
        <div class="merge-export-fields" id="merge-bounds" hidden>
          <label for="merge-from">First<input id="merge-from" type="number" min="1" step="1" value="1" required></label>
          <label for="merge-to">Last<input id="merge-to" type="number" min="1" step="1" value="1" required></label>
        </div>
        <div class="merge-row">
          <button type="submit" class="cta" id="merge-download">${icon('download')}Download</button>
          <button type="button" data-action="merge-cancel" id="merge-cancel" hidden>Cancel</button>
        </div>
        <p id="merge-format-note"></p>
      </form>
    </div>
  </aside>`
}

const mergeVisible = () => mergeOpen && mode === 'docs' && docsView === 'document'
const mergeCurrent = () => mergePreview?.sheet === mergeSheet && mergePreview.revision === doc.revision

function stopMergeRequests() {
  mergeRead?.abort()
  mergeDownload?.abort()
  mergeRead = mergeDownload = null
}

function docsPageBreak(item) {
  return item.page_break_after ? '<div class="docs-page-break" role="separator" aria-label="Page break"><span aria-hidden="true">Page break</span></div>' : ''
}

function syncMerge() {
  const panel = $('#merge-panel')
  if (!panel || !doc) return
  const visible = mergeVisible()
  panel.hidden = !visible
  $('#merge-toggle').setAttribute('aria-expanded', String(visible))
  if (!visible) {
    stopMergeRequests()
    return
  }
  const sheets = workbookSheets()
  const current = sheets.some(sheet => sheet.id === mergeSheet)
  const preview = mergePreview?.sheet === mergeSheet ? mergePreview : null
  const stale = Boolean(preview && !mergeCurrent())
  const available = Boolean(current && preview && !stale && !mergeRead && !mergeDownload)
  const draft = docsDrafts.get(paragraphId)
  const options = JSON.stringify(sheets.map(({id, name}) => [id, name]))
  const source = $('#merge-sheet')
  if (options !== mergeSheetOptions) {
    source.replaceChildren(new Option('Choose a worksheet…', ''),
      ...sheets.map(sheet => new Option(sheet.name, sheet.id)))
    mergeSheetOptions = options
  }
  source.value = current ? mergeSheet : ''
  source.disabled = Boolean(mergeDownload)
  $('#merge-source').hidden = !sheets.length
  $('#merge-no-source').hidden = sheets.length > 0
  if (preview !== mergePaintedPreview) {
    $('#merge-paper').innerHTML = preview?.paragraphs.map(item => `<p class="docs-line merge-line" data-style="${escape(item.style)}">${formattedDocText(item.text, paragraphRuns(item))}</p>${docsPageBreak(item)}`).join('') || '<p class="merge-blank">Add a paragraph to write your letter.</p>'
    mergePaintedPreview = preview
  }
  $('#merge-paper').classList.toggle('merge-stale', stale)
  $('#merge-letter').hidden = !current || !preview
  $('#merge-total').textContent = preview ? `${preview.records} ${preview.records === 1 ? 'recipient' : 'recipients'} · row ${preview.row}` : ''
  const record = $('#merge-record')
  record.max = preview?.records ?? 1
  if (document.activeElement !== record) record.value = preview?.record ?? 1
  record.disabled = !available
  $('[data-action="merge-prev"]').disabled = !available || preview.record <= 1
  $('[data-action="merge-next"]').disabled = !available || preview.record >= preview.records
  const fields = preview?.fields ?? []
  const fieldsKey = JSON.stringify(fields)
  const field = $('#merge-field')
  if (fieldsKey !== mergeFieldOptions) {
    const chosen = field.value
    field.replaceChildren(...fields.map(name => new Option(name, name)))
    if (fields.includes(chosen)) field.value = chosen
    mergeFieldOptions = fieldsKey
  }
  const hasEditor = Boolean($('#docs-text'))
  $('#merge-field-tools').hidden = !current || !fields.length
  field.disabled = !available
  $('[data-action="merge-insert"]').disabled = !available || !hasEditor || docsWorking || docsComposing
    || Boolean(draft && draft.revision !== doc.revision)
  $('#merge-template-empty').hidden = hasEditor
  $('#merge-add-paragraph').disabled = docsWorking || busy
  $('#merge-field-hint').textContent = hasEditor
    ? 'Inserts at the caret in your paragraph draft.' : 'Add a paragraph to insert a field.'
  $('#merge-export-form').hidden = !current || !preview
  $('#merge-download').disabled = !available || !preview.paragraphs.length || preview.has_fields === false
  $('#merge-cancel').hidden = !mergeDownload
  const range = $('#merge-scope').value === 'range'
  $('#merge-bounds').hidden = !range
  for (const id of ['#merge-from', '#merge-to']) {
    const input = $(id)
    input.max = preview?.records ?? 1
    input.disabled = !range || Boolean(mergeDownload)
  }
  $('#merge-format').disabled = $('#merge-scope').disabled = Boolean(mergeDownload)
  $('#merge-format-note').textContent = preview?.has_fields === false
    ? 'Insert a field and save the paragraph to download letters.'
    : $('#merge-format').value === 'docx' ? 'DOCX keeps inline styling and starts each letter on a new page.'
      : 'Plain text and Markdown omit inline styling.'
  const status = $('#merge-status')
  status.textContent = mergeRead ? 'Loading saved letter…' : mergeDownload ? 'Preparing letters…' : stale
    ? 'Project changed. Refresh the saved preview before continuing.' :
      [mergeNotice, docsDrafts.size || sheetDrafts.size ? 'Preview and downloads exclude unsaved drafts.' : ''].filter(Boolean).join(' ')
  status.hidden = !status.textContent
  $('#merge-error').textContent = mergeError
  $('#merge-error').hidden = !mergeError
  $('#merge-refresh').hidden = !current || Boolean(mergeRead || mergeDownload) || !(stale || mergeError || !preview)
}

async function loadMerge(record = 1, resetRange = false) {
  if (!mergeVisible() || mergeDownload || !workbookSheets().some(item => item.id === mergeSheet)) return
  const revision = doc.revision, sheet = mergeSheet
  mergeRead?.abort()
  const controller = new AbortController()
  mergeRead = controller
  mergeError = mergeNotice = ''
  syncMerge()
  const query = new URLSearchParams({revision, sheet, record})
  try {
    const response = await fetch(`${projectPrefix}/merge.json?${query}`, {signal: controller.signal, cache: 'no-store'})
    const data = await jsonReply(response)
    if (controller.signal.aborted || !mergeVisible() || mergeSheet !== sheet) return
    mergePreview = data
    $('#merge-record').value = data.record
    if (resetRange) {
      $('#merge-from').value = 1
      $('#merge-to').value = data.records
    }
  } catch (error) {
    if (!controller.signal.aborted) mergeError = error.message || 'Could not preview this letter.'
  } finally {
    if (mergeRead === controller) {
      mergeRead = null
      syncMerge()
    }
  }
}

async function downloadMerge(event) {
  event.preventDefault()
  if (!mergeVisible() || !mergeCurrent() || mergePreview.has_fields === false || !mergePreview.paragraphs.length
    || mergeRead || mergeDownload) return
  const {revision, sheet, records, record} = mergePreview
  const format = $('#merge-format').value, scope = $('#merge-scope').value
  const types = {docx: docxMime, txt: 'text/plain', md: 'text/markdown'}
  if (!Object.hasOwn(types, format)) return
  const query = new URLSearchParams({revision, sheet})
  if (scope !== 'all') {
    const from = scope === 'current' ? record : $('#merge-from').valueAsNumber
    const to = scope === 'current' ? record : $('#merge-to').valueAsNumber
    if (!Number.isInteger(from) || !Number.isInteger(to) || from < 1 || to < from || to > records) {
      mergeError = `Choose a range from 1 to ${records}.`
      syncMerge()
      return
    }
    query.set('from', from)
    query.set('to', to)
  }
  const controller = new AbortController()
  mergeDownload = controller
  mergeError = mergeNotice = ''
  syncMerge()
  try {
    const response = await fetch(`${projectPrefix}/merge.${format}?${query}`, {signal: controller.signal, cache: 'no-store'})
    if (!response.ok) await jsonReply(response)
    if (response.headers.get('Content-Type')?.split(';')[0] !== types[format]) throw new Error('Studio returned an invalid download.')
    const blob = await response.blob()
    if (controller.signal.aborted || !mergeVisible()) return
    if (doc.revision !== revision) {
      mergeError = 'Project changed before the download finished. Refresh the saved preview.'
      return
    }
    const filename = response.headers.get('Content-Disposition')?.match(/^attachment; filename="([\w.-]+)"$/i)?.[1]
    saveDownload(blob, filename || project.filename.replace(/\.[^.]+$/, '') + '-merge.' + format)
    mergeNotice = 'Letters downloaded.'
  } catch (error) {
    if (!controller.signal.aborted) mergeError = error.message || 'Could not download letters.'
  } finally {
    if (mergeDownload === controller) {
      mergeDownload = null
      syncMerge()
    }
  }
}

function insertMergeField() {
  const name = $('#merge-field').value, draft = docsDrafts.get(paragraphId)
  let editor = $('#docs-text')
  if (!mergeCurrent() || !editor || docsWorking || docsComposing || busy
    || !mergePreview.fields.includes(name) || (draft && draft.revision !== doc.revision)) return
  const {selectionStart, selectionEnd} = editor
  if (docsPreview) {
    docsPreview = false
    renderDocs()
    editor = $('#docs-text')
  }
  editor.setRangeText(`{{${name}}}`, selectionStart, selectionEnd, 'end')
  writeDocsDraft('text', editor.value)
  editor.focus({preventScroll: true})
  editor.scrollIntoView({block: 'nearest'})
}

function mergeAction(action) {
  if (action === 'merge-toggle') {
    mergeOpen = !mergeOpen
    if (mergeOpen) {
      if (!workbookSheets().some(sheet => sheet.id === mergeSheet)) mergeSheet = workbookSheets()[0]?.id ?? ''
      syncMerge()
      if (mergeSheet && !mergeCurrent()) {
        const previous = mergePreview?.sheet === mergeSheet ? mergePreview : null
        loadMerge(previous?.record ?? 1, !previous)
      }
      if (mergeSheet) $('#merge-sheet').focus()
      else $('#merge-no-source [data-action="sheet-attach:recipients"]').focus()
    } else {
      syncMerge()
      $('#merge-toggle').focus({preventScroll: true})
    }
    return
  }
  if (!mergeVisible()) return
  if (action === 'merge-refresh') loadMerge(1, true)
  else if (action === 'merge-insert') insertMergeField()
  else if (action === 'merge-cancel') mergeDownload?.abort()
  else if (mergeCurrent() && !mergeRead && !mergeDownload) {
    if (action === 'merge-prev' && mergePreview.record > 1) loadMerge(mergePreview.record - 1)
    if (action === 'merge-next' && mergePreview.record < mergePreview.records) loadMerge(mergePreview.record + 1)
  }
}

function setupDocsMerge() {
  $('#merge-sheet').addEventListener('change', event => {
    mergeSheet = event.target.value
    stopMergeRequests()
    mergePreview = null
    mergeError = mergeNotice = ''
    syncMerge()
    if (mergeSheet) loadMerge(1, true)
  })
  const record = $('#merge-record')
  const chooseRecord = () => {
    const value = record.valueAsNumber
    if (Number.isInteger(value) && record.validity.valid && mergeCurrent()) {
      if (value !== mergePreview.record) loadMerge(value)
    } else record.value = mergePreview?.record ?? 1
  }
  record.addEventListener('change', chooseRecord)
  record.addEventListener('keydown', event => {
    if (event.key !== 'Enter') return
    event.preventDefault()
    chooseRecord()
  })
  $('#merge-scope').addEventListener('change', syncMerge)
  $('#merge-format').addEventListener('change', syncMerge)
  $('#merge-export-form').addEventListener('submit', downloadMerge)
}

const slideLayouts={title:'Title',content:'Content',section:'Section', 'two-column':'Two columns','title-only':'Title only',blank:'Blank'}
const slideThemes={paper:'Paper',midnight:'Midnight',citrus:'Citrus'}
const slideDrafts=new Map()
const slideTextLimits={title:1024,body:65536,secondary:65536,notes:65536}
let slideId='', slideBusy=false, slideMessage='', slidePresentation, slideRemoval
const deckSlides=()=>doc?.docs?.deck?.slides ?? []
const deckTheme=()=>doc?.docs?.deck?.theme ?? 'paper'
const savedSlide=()=>deckSlides().find(slide=>slide.id===slideId)
const slideLabel=(slide,index)=>slide.title.trim().replace(/\s+/g,' ') || 'Slide '+(index+1)
const slideExcerpt = text=>Array.from(text.slice(0,160)).slice(0,60).join('')
const draftSlide=slide=>({...slide,...slideDrafts.get(slide.id)?.fields})

window.addEventListener('beforeunload',event=>{
  if (!slideDrafts.size) return
  event.preventDefault()
  event.returnValue=''
})

function slideArtwork(slide,theme,thumbnail=false) {
  const {title,body,secondary}=slide
  const renderText=text=>escape(thumbnail?text.slice(0,160):text)
  const heading=slide.layout==='blank'?'':`<h2>${renderText(title)}</h2>`
  const content=['title','content','section','two-column'].includes(slide.layout)?
    `<div class="slide-art-copy"><p>${renderText(body)}</p>${slide.layout==='two-column'?`<p>${renderText(secondary)}</p>`:''}</div>`:''
  return `<article class="slide-art" data-theme="${theme}" data-layout="${slide.layout}" ${thumbnail?'aria-hidden="true"':''}>${heading}${content}</article>`
}

const slidesPptxType='application/vnd.openxmlformats-officedocument.presentationml.presentation'
let slidesExportRequest, slidesExportMessage='', slidesExportView='pptx', slidesExportOpener
let slideRender, slideRenderMessage=''
let slidesGif, slidesGifMessage=''
function slidesExportDialog() {
  return `<dialog id="slides-export-dialog" aria-labelledby="slides-export-title">
    <h2 id="slides-export-title">Export slides</h2>
    <div class="slides-export-tabs" role="group" aria-label="Slide export type">
      <button id="slides-export-powerpoint" type="button" aria-pressed="true">PowerPoint</button>
      <button id="slides-export-image" type="button" aria-pressed="false">Slide image</button>
      <button id="slides-export-gif" type="button" aria-pressed="false">Animated GIF</button>
      <button id="slides-export-pdf" type="button" aria-pressed="false">PDF</button>
    </div>
    <div class="slides-export-body" id="slides-export-pptx-panel">
      <p id="slides-export-help">Download an editable .pptx from the saved deck. The export uses the saved text fields for each slide’s layout.</p>
      <section class="slides-export-option" aria-labelledby="slides-export-visible-title">
        <h3 id="slides-export-visible-title">Visible slides</h3>
        <p>For sharing. Leaves out hidden slides and all speaker notes.</p>
        <button id="slides-export-visible" class="cta" type="button">${icon('download')}Download visible slides</button>
      </section>
      <section class="slides-export-option" aria-labelledby="slides-export-full-title">
        <h3 id="slides-export-full-title">Full deck</h3>
        <p>Includes hidden slides and speaker notes.</p>
        <button id="slides-export-full" type="button">${icon('download')}Download full deck</button>
      </section>
      <p id="slides-export-availability" class="muted" hidden></p>
      <p id="slides-export-status" role="status" hidden></p>
    </div>
    ${slideRenderPanel()}
    ${slidesGifPanel()}
    ${slidesPdfPanel()}
    <footer class="slides-export-footer"><button id="slides-export-close" type="button">Close</button>
      <button class="cta" id="slide-render-save" type="button" hidden disabled>${icon('download')}Download image</button>
      <button class="cta" id="slides-gif-save" type="button" hidden disabled>${icon('download')}Download GIF</button>
      <button class="cta" id="slides-pdf-save" type="button" hidden disabled>${icon('download')}Download PDF</button>
    </footer>
  </dialog>`
}

function slidesGifPanel() {
  return `<div id="slides-gif-panel" class="slides-export-body" hidden>
    <p class="muted">Animates slides from the saved deck. Unsaved edits and speaker notes are omitted.</p>
    <div class="slides-gif-settings">
      <label>Width (px)<input id="slides-gif-width" type="number" min="16" max="3840" step="1" value="960" list="slides-gif-sizes"></label>
      <datalist id="slides-gif-sizes"><option value="640" label="Small"><option value="960" label="Medium"><option value="1280" label="Large"><option value="1920" label="Extra large"></datalist>
      <label>Seconds per slide<input id="slides-gif-seconds" type="number" min="0.1" max="600" step="any" value="5"></label>
    </div>
    <label class="slides-gif-range-label">Slides<input id="slides-gif-range" type="text" maxlength="8192" placeholder="All slides" aria-describedby="slides-gif-range-help"></label>
    <p id="slides-gif-range-help" class="muted">Use slide numbers or ranges such as 1–3, 5. Numbers refer to positions in the whole deck.</p>
    <div class="slides-gif-options">
      <label><input id="slides-gif-include-hidden" type="checkbox"> Include hidden slides</label>
      <label><input id="slides-gif-once" type="checkbox"> Play once</label>
    </div>
    <p id="slides-gif-summary" class="muted"></p>
    <div class="slide-render-feedback">
      <button id="slides-gif-preview" type="button">Preview GIF</button>
      <button id="slides-gif-replay" type="button" hidden>Replay</button>
      <p id="slides-gif-status" role="status" hidden></p>
    </div>
    <figure id="slides-gif-screen" aria-label="Animated slide preview" hidden>
      <img id="slides-gif-image" alt="Animated slide preview">
    </figure>
  </div>`
}

const slidePdfPaper={letter:[612,792],legal:[612,1008],a4:[595,842],a3:[842,1191]}
const slidePdfGrid={1:[1,1],2:[1,2],3:[1,3],4:[2,2],6:[2,3],9:[3,3]}
let slidesPdfRequest, slidesPdfMessage=''
function slidesPdfPanel() {
  return `<form id="slides-pdf-panel" class="slides-export-body" hidden>
    <p class="muted">Exports the saved deck. Unsaved edits are omitted.</p>
    <div class="slides-pdf-fields">
      <label>Layout<select id="slides-pdf-layout"><option value="slides">Full slides</option><option value="handouts">Handouts</option><option value="notes">Speaker notes</option></select></label>
      <label>Slides<input id="slides-pdf-range" type="text" placeholder="All slides" maxlength="8192" aria-describedby="slides-pdf-range-help"></label>
    </div>
    <p id="slides-pdf-range-help" class="muted">Enter deck positions such as 1–3, 5.</p>
    <div class="slides-pdf-checks">
      <label><input id="slides-pdf-include-hidden" type="checkbox"> Include hidden slides</label>
      <label><input id="slides-pdf-text-layer" type="checkbox" checked> Searchable text</label>
    </div>
    <p id="slides-pdf-notes-warning" class="slide-render-warning" hidden>Speaker notes are included in the downloaded PDF.</p>
    <fieldset id="slides-pdf-print-options" hidden disabled aria-label="Print settings">
      <label>Paper<select id="slides-pdf-paper"><option value="letter">Letter</option><option value="legal">Legal</option><option value="a4">A4</option><option value="a3">A3</option></select></label>
      <label>Orientation<select id="slides-pdf-orientation"><option value="portrait">Portrait</option><option value="landscape">Landscape</option></select></label>
      <label id="slides-pdf-per-page-option" hidden>Slides per page<select id="slides-pdf-per-page">${[1,2,3,4,6,9].map(count=>`<option value="${count}" ${count===6?'selected':''}>${count===3?'3 + lines':count}</option>`).join('')}</select></label>
      <label class="slides-pdf-frame-label"><input id="slides-pdf-frame" type="checkbox" checked> Frame slides</label>
    </fieldset>
    <figure id="slides-pdf-preview" aria-label="Illustrative layout preview">
      <div id="slides-pdf-page" aria-hidden="true"></div>
      <figcaption><strong id="slides-pdf-page-count"></strong><span id="slides-pdf-page-size"></span></figcaption>
    </figure>
    <p id="slides-pdf-status" role="status" hidden></p>
  </form>`
}

function slidesPdfOptions() {
  const layout=$('#slides-pdf-layout').value, paper=$('#slides-pdf-paper').value, orientation=$('#slides-pdf-orientation').value
  const range=$('#slides-pdf-range').value.trim().replace(/[–—]/g,'-')
  const includeHidden=$('#slides-pdf-include-hidden').checked, textLayer=$('#slides-pdf-text-layer').checked
  const perPage=layout==='handouts'?Number($('#slides-pdf-per-page').value):1
  const frame=$('#slides-pdf-frame').checked
  const {count,error}=slideExportSelection(range,includeHidden)
  const [width,height]=layout==='slides'?[960,540]:orientation==='portrait'?slidePdfPaper[paper]:[...slidePdfPaper[paper]].reverse()
  return {layout,paper,orientation,range,includeHidden,textLayer,perPage,frame,count,error,width,height}
}

function syncSlidesPdf() {
  if (slidesExportView!=='pdf' || !$('#slides-export-dialog').open) return
  if (slidesPdfRequest && slidesPdfRequest.revision!==doc.revision) {
    clearSlidesPdf()
    slidesPdfMessage='The saved deck changed. Download again from the latest revision.'
  }
  const options=slidesPdfOptions(), {layout,perPage,width,height,count}=options
  const printing=layout!=='slides', handouts=layout==='handouts'
  const settings=$('#slides-pdf-print-options')
  settings.hidden=settings.disabled=!printing
  $('#slides-pdf-per-page-option').hidden=!handouts
  $('#slides-pdf-per-page').disabled=!handouts
  $('#slides-pdf-notes-warning').hidden=layout!=='notes'
  const page=$('#slides-pdf-page'), [columns,rows]=slidePdfGrid[perPage]
  page.dataset.layout=layout
  page.dataset.frame=String(printing && options.frame)
  page.dataset.ruled=String(perPage===3)
  page.style.setProperty('--pdf-page-ratio',String(width/height))
  page.style.setProperty('--pdf-cols',String(columns))
  page.style.setProperty('--pdf-rows',String(rows))
  page.innerHTML=Array.from({length:perPage},()=>'<div class="slides-pdf-cell"><i></i></div>').join('')
  const pages=count?Math.ceil(count/perPage):0
  $('#slides-pdf-page-count').textContent=`${pages} ${pages===1?'page':'pages'}`
  $('#slides-pdf-page-size').textContent=layout==='slides'?'960 × 540 pt · One slide per page':`${options.paper.toUpperCase()} · ${options.orientation}`
  const status=$('#slides-pdf-status')
  status.textContent=slidesPdfMessage || options.error || ''
  status.hidden=!status.textContent
  $('#slides-pdf-save').disabled=Boolean(options.error || slidesPdfRequest)
  $('#slides-export-close').textContent=slidesPdfRequest?'Cancel download':'Close'
}

function clearSlidesPdf() {
  slidesPdfRequest?.controller.abort()
  slidesPdfRequest=undefined
  slidesPdfMessage=''
}

async function downloadSlidesPdf() {
  const dialog=$('#slides-export-dialog')
  if (!dialog.open || slidesExportView!=='pdf' || mode!=='docs' || docsView!=='slides' || busy || slidesPdfRequest) return
  const options=slidesPdfOptions()
  if (options.error) return
  const controller=new AbortController(), revision=doc.revision
  const request={controller,revision}
  slidesPdfRequest=request
  slidesPdfMessage='Preparing the PDF…'
  syncSlidesPdf()
  let message=''
  try {
    const query=new URLSearchParams({revision,layout:options.layout})
    if (options.range) query.set('slides',options.range.replace(/\s/g,''))
    if (options.includeHidden) query.set('include_hidden','true')
    if (!options.textLayer) query.set('text_layer','false')
    if (options.layout!=='slides') {
      query.set('paper',options.paper)
      query.set('orientation',options.orientation)
      query.set('frame',String(options.frame))
      if (options.layout==='handouts') query.set('per_page',String(options.perPage))
    }
    const response=await fetch(projectPrefix+'/slides.pdf?'+query,{signal:controller.signal})
    if (!response.ok) {
      const data=await response.json().catch(()=>null)
      throw Error(response.status===409?'The saved deck changed. Download again from the latest revision.':
        (data?.error || `Could not export PDF (HTTP ${response.status}).`))
    }
    const blob=await response.blob()
    if (slidesPdfRequest!==request || controller.signal.aborted || !dialog.open || slidesExportView!=='pdf' ||
        mode!=='docs' || docsView!=='slides') return
    const current=await readState(stateTag)
    if (slidesPdfRequest!==request || controller.signal.aborted || !dialog.open || slidesExportView!=='pdf') return
    if (current && current.next.revision>doc.revision) acceptState(current)
    if (doc.revision!==revision || current && current.next.revision!==revision)
      throw Error('The saved deck changed. Download again from the latest revision.')
    const disposition=response.headers.get('Content-Disposition') ?? ''
    if (!blob.size || blob.type.split(';')[0]!=='application/pdf' || !/^attachment\b/i.test(disposition))
      throw Error('Studio did not return a PDF.')
    const name=/filename="([a-z0-9][a-z0-9._-]*[.]pdf)"/i.exec(disposition)?.[1]
    saveDownload(blob,name || project.filename.replace(/\.[^.]+$/,'')+'-'+options.layout+'.pdf')
    message='Download started.'
  } catch(error) {
    if (!controller.signal.aborted) message=error.message || 'Could not export PDF.'
  } finally {
    if (slidesPdfRequest===request) {
      slidesPdfRequest=undefined
      slidesPdfMessage=message
      syncSlidesPdf()
    }
  }
}

function setupSlidesPdf() {
  const panel=$('#slides-pdf-panel')
  $('#slides-export-pdf').addEventListener('click',()=>setSlidesExportView('pdf'))
  panel.addEventListener('submit',event=>{event.preventDefault();downloadSlidesPdf()})
  panel.addEventListener('input',()=>{
    clearSlidesPdf()
    syncSlidesPdf()
  })
  $('#slides-pdf-save').addEventListener('click',downloadSlidesPdf)
}

function slideExportSelection(range,includeHidden) {
  const deck=deckSlides(), picked=new Set()
  if (range.length>8192) return {error:'Keep the slide range at or below 8192 characters.'}
  if (range) {
    for (const part of range.split(',')) {
      const pair=/^(\d+)\s*(?:-\s*(\d+))?$/.exec(part.trim())
      const first=Number(pair?.[1]), last=Number(pair?.[2] ?? pair?.[1])
      if (!pair || Math.min(first,last)<1 || Math.max(first,last)>deck.length) return {error:`Enter slide numbers from 1 to ${deck.length}, or leave Slides blank for all.`}
      for (let index=Math.min(first,last);index<=Math.max(first,last);index++) picked.add(index)
    }
  }
  const count=deck.filter((slide,index)=>(!range || picked.has(index+1)) && (includeHidden || !slide.hidden)).length
  if (!count) return {error:deck.length?'No visible slides in this selection. Change the range or include hidden slides.':'Add a slide before exporting.'}
  return {count}
}

function slidesGifOptions() {
  const width=$('#slides-gif-width').valueAsNumber, seconds=$('#slides-gif-seconds').valueAsNumber
  const once=$('#slides-gif-once').checked, includeHidden=$('#slides-gif-include-hidden').checked
  const range=$('#slides-gif-range').value.trim().replace(/[–—]/g,'-')
  if (!Number.isInteger(width) || width<16 || width>3840) return {error:'Enter a whole width from 16 to 3840 pixels.'}
  if (!Number.isFinite(seconds) || seconds<.1 || seconds>600) return {error:'Enter a duration from 0.1 to 600 seconds.'}
  const {count,error:selectionError}=slideExportSelection(range,includeHidden)
  if (selectionError) return {error:selectionError}
  const height=Math.round(width*9/16)
  const error=width*height*count>240_000_000?'Reduce the width or select fewer slides. GIF export is limited to 240 million total pixels.':''
  return {width,height,seconds,once,includeHidden,range,count,error}
}

function clearSlidesGif() {
  slidesGif?.controller.abort()
  if (slidesGif?.url) URL.revokeObjectURL(slidesGif.url)
  slidesGif=undefined
  $('#slides-gif-image')?.removeAttribute('src')
}

function syncSlidesGif() {
  if (slidesExportView!=='gif' || !$('#slides-export-dialog').open) return
  if (slidesGif && slidesGif.revision!==doc.revision) {
    clearSlidesGif()
    slidesGifMessage='The saved deck changed. Preview again before downloading.'
  }
  const options=slidesGifOptions(), working=slidesGif?.loading || slidesGif?.checking
  const message=slidesGifMessage || options.error
  $('#slides-gif-summary').textContent=options.count?
    `${options.count} ${options.count===1?'slide':'slides'} · ${options.width} × ${options.height} px · ${(options.count*Math.round(options.seconds*100)/100).toLocaleString()} s · ${options.once?'plays once':'loops'}`:''
  const status=$('#slides-gif-status')
  status.textContent=message ?? ''
  status.hidden=!message
  $('#slides-gif-preview').disabled=Boolean(working || options.error)
  $('#slides-gif-preview').textContent=slidesGif?.loading?'Rendering…':'Preview GIF'
  $('#slides-gif-save').disabled=!slidesGif?.blob || Boolean(working)
  $('#slides-gif-screen').hidden=!slidesGif?.blob
  $('#slides-gif-replay').hidden=!slidesGif?.blob || !options.once
}

async function previewSlidesGif() {
  const dialog=$('#slides-export-dialog')
  if (!dialog.open || slidesExportView!=='gif' || mode!=='docs' || docsView!=='slides' || slidesGif?.loading || slidesGif?.checking) return
  const options=slidesGifOptions()
  if (options.error) return
  clearSlidesGif()
  const controller=new AbortController(), render={controller,revision:doc.revision,loading:true}
  slidesGif=render
  slidesGifMessage='Rendering animation from the saved deck…'
  syncSlidesGif()
  try {
    const latest=await readState(stateTag)
    if (slidesGif!==render || controller.signal.aborted) return
    if (latest && latest.next.revision!==render.revision) {
      if (latest.next.revision>doc.revision) acceptState(latest)
      if (slidesGif===render) throw Error('The saved deck changed. Preview again.')
      return
    }
    const query=new URLSearchParams({revision:render.revision,width:options.width,seconds_per_slide:options.seconds})
    if (options.once) query.set('once','true')
    if (options.includeHidden) query.set('include_hidden','true')
    if (options.range) query.set('slides',options.range.replace(/\s/g,''))
    const response=await fetch(projectPrefix+'/slides.gif?'+query,{signal:controller.signal})
    if (!response.ok) {
      const data=await response.json().catch(()=>null)
      throw Error(response.status===409?'The saved deck changed. Preview again.':
        (data?.error || `Could not render GIF (HTTP ${response.status}).`))
    }
    const blob=await response.blob()
    if (slidesGif!==render || controller.signal.aborted || doc.revision!==render.revision) return
    if (!blob.size || blob.type.split(';')[0]!=='image/gif') throw Error('Studio did not return an animated GIF.')
    render.url=URL.createObjectURL(blob)
    const image=$('#slides-gif-image')
    image.src=render.url
    await image.decode()
    if (slidesGif!==render || controller.signal.aborted) return
    if (image.naturalWidth!==options.width || image.naturalHeight!==options.height) throw Error('Studio returned unexpected GIF dimensions.')
    const disposition=response.headers.get('Content-Disposition') ?? ''
    render.filename=/filename="([a-z0-9][a-z0-9._-]*[.]gif)"/i.exec(disposition)?.[1]
      || project.filename.replace(/\.[^.]+$/,'')+'-slides.gif'
    render.blob=blob
    slidesGifMessage=''
  } catch(error) {
    if (slidesGif===render && !controller.signal.aborted) {
      if (render.url) URL.revokeObjectURL(render.url)
      render.url=undefined
      $('#slides-gif-image').removeAttribute('src')
      slidesGifMessage=error.message || 'Could not render the GIF.'
    }
  } finally {
    if (slidesGif===render) {
      render.loading=false
      syncSlidesGif()
    }
  }
}

async function saveSlidesGif() {
  const render=slidesGif
  if (!render?.blob || render.checking || doc.revision!==render.revision) return
  render.checking=true
  slidesGifMessage='Checking saved revision…'
  syncSlidesGif()
  try {
    const current=await readState(stateTag)
    if (slidesGif!==render || render.controller.signal.aborted) return
    if (current && current.next.revision!==render.revision) {
      clearSlidesGif()
      slidesGifMessage='The saved deck changed. Preview again before downloading.'
      if (current.next.revision>doc.revision) acceptState(current)
      syncSlidesGif()
      return
    }
    if ($('#slides-export-dialog').open && slidesExportView==='gif' && doc.revision===render.revision) {
      saveDownload(render.blob,render.filename)
      slidesGifMessage='Download started.'
    }
  } catch(error) {
    if (slidesGif===render) slidesGifMessage=error.message || 'Could not check the saved revision.'
  } finally {
    if (slidesGif===render) {
      render.checking=false
      syncSlidesGif()
    }
  }
}

function setupSlidesGif() {
  $('#slides-export-gif').addEventListener('click',()=>setSlidesExportView('gif'))
  $('#slides-gif-panel').addEventListener('input',event=>{
    if (!event.target.matches('input')) return
    clearSlidesGif()
    slidesGifMessage=''
    syncSlidesGif()
  })
  $('#slides-gif-preview').addEventListener('click',previewSlidesGif)
  $('#slides-gif-save').addEventListener('click',saveSlidesGif)
  $('#slides-gif-replay').addEventListener('click',()=>{
    if (!slidesGif?.blob) return
    const image=$('#slides-gif-image')
    URL.revokeObjectURL(slidesGif.url)
    slidesGif.url=URL.createObjectURL(slidesGif.blob)
    image.src=slidesGif.url
  })
}

function slideRenderPanel() {
  return `<div class="slides-export-body" id="slide-render-panel" hidden>
    <p id="slide-render-title"></p>
    <p class="muted" id="slide-render-scope">Renders the saved text for the current layout. Speaker notes are omitted.</p>
    <p id="slide-render-hidden" class="slide-render-warning" hidden>This slide is hidden in the deck and will be included in the image.</p>
    <div class="slide-render-controls">
      <label>Format<select id="slide-render-format"><option value="png">PNG</option><option value="jpeg">JPEG</option></select></label>
      <label>Scale<select id="slide-render-scale"><option value="1">1×</option><option value="2">2×</option><option value="3">3×</option><option value="4">4×</option></select></label>
      <output id="slide-render-dimensions" aria-label="Image dimensions"></output>
    </div>
    <label class="slide-render-background" id="slide-render-background"><input type="checkbox" id="slide-render-transparent"> Transparent background</label>
    <figure id="slide-render-preview" aria-label="Rendered slide preview">
      <img id="slide-render-image" alt="Rendered slide" hidden>
      <span id="slide-render-placeholder">Preview appears here</span>
    </figure>
    <div class="slide-render-feedback">
      <p id="slide-render-status" role="status" hidden></p>
      <button type="button" id="slide-render-refresh">Refresh preview</button>
    </div>
  </div>`
}

function clearSlideRender() {
  slideRender?.controller.abort()
  if (slideRender?.url) URL.revokeObjectURL(slideRender.url)
  slideRender=undefined
  const image=$('#slide-render-image')
  if (image) {
    image.hidden=true
    image.removeAttribute('src')
  }
}

function syncSlideRender() {
  const active=slidesExportView==='image' && $('#slides-export-dialog').open
  if (!active) return
  const slide=savedSlide(), dimensions=$('#slide-render-dimensions'), scale=Number($('#slide-render-scale').value)
  if (slideRender && (slideRender.id!==slide?.id || slideRender.revision!==doc.revision)) {
    clearSlideRender()
    slideRenderMessage='The saved slide or selection changed. Refresh the preview.'
  }
  const scope=$('#slide-render-scope')
  scope.textContent=slideDrafts.has(slide?.id)?'Renders the saved layout and text. Unsaved changes and speaker notes are omitted.':
    'Renders the saved text for the current layout. Speaker notes are omitted.'
  $('#slide-render-title').textContent=slide ? slideLabel(slide,deckSlides().indexOf(slide)) : 'No slide selected'
  $('#slide-render-hidden').hidden=!slide?.hidden
  const png=$('#slide-render-format').value==='png'
  $('#slide-render-background').hidden=!png
  $('#slide-render-transparent').disabled=!png
  $('#slide-render-preview').classList.toggle('transparent',png && $('#slide-render-transparent').checked)
  dimensions.textContent=`${960*scale} × ${540*scale} px`
  $('#slide-render-placeholder').hidden=Boolean(slideRender?.blob)
  const status=$('#slide-render-status')
  status.textContent=slideRenderMessage
  status.hidden=!slideRenderMessage
  $('#slide-render-save').disabled=!slideRender?.blob || Boolean(slideRender.checking)
  $('#slide-render-refresh').disabled=!slide || Boolean(slideRender?.loading || slideRender?.checking)
}

function waitForRenderRetry(signal,delay) {
  return new Promise(resolve=>{
    if (signal.aborted) {resolve();return}
    const done=()=>{
      clearTimeout(timer)
      signal.removeEventListener('abort',done)
      resolve()
    }
    const timer=setTimeout(done,delay)
    signal.addEventListener('abort',done,{once:true})
  })
}

async function requestSlideRender(url,render) {
  const signal=render.controller.signal, backoff=[150,300,600,1200,1800,2400]
  for (let attempt=0; slideRender===render && !signal.aborted; attempt++) {
    const response=await fetch(url,{signal})
    if (response.status!==503 || attempt===backoff.length) return response
    await response.body?.cancel()
    if (slideRender!==render || signal.aborted) return null
    slideRenderMessage='Waiting for the render queue…'
    syncSlideRender()
    await waitForRenderRetry(signal,backoff[attempt])
  }
  return null
}

async function loadSlideRender(refresh=false) {
  const dialog=$('#slides-export-dialog')
  if (!dialog.open || slidesExportView!=='image' || mode!=='docs' || docsView!=='slides') return
  const slide=savedSlide()
  clearSlideRender()
  if (!slide) {syncSlideRender();return}
  const format=$('#slide-render-format').value, scale=Number($('#slide-render-scale').value), ext=format==='jpeg'?'jpg':'png'
  const controller=new AbortController()
  const render={controller,id:slide.id,revision:doc.revision,loading:true}
  slideRender=render
  slideRenderMessage='Rendering preview…'
  syncSlideRender()
  try {
    if (!refresh) await waitForRenderRetry(controller.signal,180)
    if (slideRender!==render || controller.signal.aborted) return
    if (refresh) {
      const current=await readState()
      if (slideRender!==render) return
      render.revision=current.next.revision
      if (current.next.revision>=doc.revision) acceptState(current)
    }
    if (slideRender!==render || render.revision!==doc.revision || savedSlide()?.id!==render.id) return
    const query=new URLSearchParams({revision:render.revision,id:render.id,scale})
    if (format==='png' && $('#slide-render-transparent').checked) query.set('transparent','true')
    const response=await requestSlideRender(projectPrefix+'/slide.'+ext+'?'+query,render)
    if (!response || slideRender!==render || controller.signal.aborted) return
    if (!response.ok) {
      const data=await response.json().catch(()=>null)
      throw Error(response.status===409?'The deck changed. Refresh the preview to use the latest revision.':
        (data?.error || `Could not render slide (HTTP ${response.status}).`))
    }
    const blob=await response.blob()
    if (slideRender!==render || controller.signal.aborted || savedSlide()?.id!==render.id || doc.revision!==render.revision) return
    if (!blob.size || blob.type.split(';')[0]!=='image/'+format) throw Error('Studio did not return a slide image.')
    const disposition=response.headers.get('Content-Disposition') ?? ''
    render.filename=new RegExp('filename="([a-z0-9][a-z0-9._-]*[.]'+ext+')"','i').exec(disposition)?.[1]
      || project.filename.replace(/\.[^.]+$/,'')+'-'+render.id+'.'+ext
    render.url=URL.createObjectURL(blob)
    const image=$('#slide-render-image')
    image.src=render.url
    await image.decode()
    if (slideRender!==render || controller.signal.aborted) return
    if (image.naturalWidth!==960*scale || image.naturalHeight!==540*scale) throw Error('Studio returned unexpected image dimensions.')
    render.blob=blob
    image.hidden=false
    slideRenderMessage=''
  } catch(error) {
    if (slideRender===render && !controller.signal.aborted) {
      if (render.url) URL.revokeObjectURL(render.url)
      render.url=undefined
      $('#slide-render-image').removeAttribute('src')
      slideRenderMessage=error.message || 'Could not render the preview.'
    }
  } finally {
    if (slideRender===render) {
      render.loading=false
      syncSlideRender()
    }
  }
}

async function saveSlideRender() {
  const render=slideRender
  if (!render?.blob || render.checking || doc.revision!==render.revision || savedSlide()?.id!==render.id) return
  render.checking=true
  slideRenderMessage='Checking saved revision…'
  syncSlideRender()
  try {
    const current=await readState(stateTag)
    if (slideRender!==render || render.controller.signal.aborted) return
    if (current && current.next.revision!==render.revision) {
      clearSlideRender()
      slideRenderMessage='The deck changed. Refresh the preview before downloading.'
      if (current.next.revision>doc.revision) acceptState(current)
      syncSlideRender()
      return
    }
    if (document.querySelector('#slides-export-dialog').open && slidesExportView==='image' &&
        savedSlide()?.id===render.id && doc.revision===render.revision) {
      saveDownload(render.blob,render.filename)
      slideRenderMessage='Download started.'
    }
  } catch(error) {
    if (slideRender===render) slideRenderMessage=error.message || 'Could not check the project revision.'
  } finally {
    if (slideRender===render) {
      render.checking=false
      syncSlideRender()
    }
  }
}

function setSlidesExportView(view) {
  if (view!=='image') clearSlideRender()
  if (view!=='gif') {clearSlidesGif();slidesGifMessage=''}
  if (view!=='pdf') clearSlidesPdf()
  if (view!=='pptx') {
    slidesExportRequest?.abort()
    slidesExportRequest=undefined
    slidesExportMessage=''
  }
  slidesExportView=view
  syncSlidesExport()
  if (view==='image') loadSlideRender()
}

function openSlidesExport(opener,view) {
  const dialog=$('#slides-export-dialog')
  if (!deckSlides().length || dialog.open) return
  slidesExportMessage=''
  slideRenderMessage=''
  slidesExportOpener=opener
  $('#slides-pdf-panel').reset()
  dialog.showModal()
  setSlidesExportView(view)
  const first=view==='image'?$('#slide-render-format'):$('#slides-export-visible')
  if (first.disabled) $('#slides-export-close').focus()
  else first.focus()
}

function syncSlidesExport() {
  const deck=deckSlides(), visible=deck.some(slide=>!slide.hidden), running=Boolean(slidesExportRequest)
  const trigger=$('#slides-export')
  if (!trigger) return
  const status=$('#slides-export-status'), availability=$('#slides-export-availability')
  trigger.disabled=!deck.length
  trigger.title=deck.length?'Export slides':'Add a slide to export PowerPoint'
  $('#slides-export-visible').disabled=running || !visible
  $('#slides-export-full').disabled=running || !deck.length
  $('#slides-export-close').textContent=running?'Cancel download':'Close'
  availability.textContent=deck.length?'All slides are hidden. Export the full deck or unhide a slide.':'Add a slide before exporting.'
  availability.hidden=visible
  status.textContent=slidesExportMessage
  status.hidden=!slidesExportMessage
  const image=slidesExportView==='image', gif=slidesExportView==='gif', pdf=slidesExportView==='pdf'
  $('#slides-export-powerpoint').setAttribute('aria-pressed',String(!image&&!gif&&!pdf))
  $('#slides-export-image').setAttribute('aria-pressed',String(image))
  $('#slides-export-image').disabled=!savedSlide()
  $('#slides-export-gif').setAttribute('aria-pressed',String(gif))
  $('#slides-export-pdf').setAttribute('aria-pressed',String(pdf))
  $('#slides-export-pptx-panel').hidden=image||gif||pdf
  $('#slides-pdf-panel').hidden=!pdf
  $('#slides-pdf-save').hidden=!pdf
  syncSlidesPdf()
  $('#slides-gif-panel').hidden=!gif
  $('#slides-gif-save').hidden=!gif
  syncSlidesGif()
  $('#slide-render-panel').hidden=!image
  $('#slide-render-save').hidden=!image
  syncSlideRender()
}

function closeSlidesExport() {
  clearSlidesPdf()
  clearSlideRender()
  clearSlidesGif()
  slidesGifMessage=''
  slidesExportRequest?.abort()
  slidesExportRequest=undefined
  const dialog=$('#slides-export-dialog')
  if (dialog?.open) dialog.close()
}

async function downloadSlidesPptx(visible) {
  const dialog=$('#slides-export-dialog')
  if (!dialog.open || mode!=='docs' || docsView!=='slides' || busy || slideBusy || slidesExportRequest ||
      !deckSlides().some(slide=>!visible||!slide.hidden)) return
  const controller=new AbortController(), revision=doc.revision, prefix=projectPrefix
  slidesExportRequest=controller
  slidesExportMessage='Preparing PowerPoint…'
  syncSlidesExport()
  let message=''
  try {
    const query=new URLSearchParams({revision,visible})
    const response=await fetch(prefix+'/slides.pptx?'+query,{signal:controller.signal})
    if (!response.ok) {
      const data=await response.json().catch(()=>null)
      throw Error(response.status===409?'The deck changed. Download again from the latest revision.':
        (data?.error || `Could not export PowerPoint (HTTP ${response.status}).`))
    }
    const blob=await response.blob()
    const disposition=response.headers.get('Content-Disposition') ?? ''
    if (blob.type.split(';')[0]!==slidesPptxType || !blob.size || !/^attachment\b/i.test(disposition))
      throw Error('Studio did not return a PowerPoint file.')
    if (controller.signal.aborted || !dialog.open || mode!=='docs' || docsView!=='slides' || projectPrefix!==prefix) return
    if (doc.revision!==revision) throw Error('The deck changed. Download again from the latest revision.')
    const name=/filename="([a-z0-9][a-z0-9._-]*[.]pptx)"/i.exec(disposition)?.[1]
    saveDownload(blob,name || project.filename.replace(/\.[^.]+$/,'')+(visible?'-visible-slides.pptx':'-full-deck.pptx'))
    message='Download started.'
  } catch(error) {
    if (!controller.signal.aborted) message=error.message || 'Could not export PowerPoint.'
  } finally {
    if (slidesExportRequest===controller) {
      slidesExportRequest=undefined
      slidesExportMessage=message
      syncSlidesExport()
    }
  }
}

function setupSlidesExport() {
  setupSlidesGif()
  setupSlidesPdf()
  const dialog=$('#slides-export-dialog')
  $('#slides-export').addEventListener('click',event=>openSlidesExport(event.currentTarget,'pptx'))
  $('#slides-export-powerpoint').addEventListener('click',()=>setSlidesExportView('pptx'))
  $('#slides-export-image').addEventListener('click',()=>setSlidesExportView('image'))
  $('#slide-render-format').addEventListener('change',()=>loadSlideRender())
  $('#slide-render-scale').addEventListener('change',()=>loadSlideRender())
  $('#slide-render-transparent').addEventListener('input',()=>loadSlideRender())
  $('#slide-render-refresh').addEventListener('click',()=>loadSlideRender(true))
  $('#slide-render-save').addEventListener('click',saveSlideRender)
  $('#slides-export-visible').addEventListener('click',()=>downloadSlidesPptx(true))
  $('#slides-export-full').addEventListener('click',()=>downloadSlidesPptx(false))
  $('#slides-export-close').addEventListener('click',closeSlidesExport)
  dialog.addEventListener('cancel',event=>{event.preventDefault();closeSlidesExport()})
  dialog.addEventListener('close',()=>{
    if (mode==='docs' && docsView==='slides') {
      const opener=slidesExportOpener?.isConnected?slidesExportOpener:document.getElementById(slidesExportOpener?.id)
      const focus=opener ?? $('#slides-export')
      focus?.focus({preventScroll:true})
    }
    slidesExportOpener=undefined
  })
}

const slidesPptxMaxBytes=32*1024*1024
let slidesImportOpener, slidesOpening=false
function slidesImportDialog() {
  return `<dialog id="slides-import-dialog" aria-labelledby="slides-import-title">
    <h2 id="slides-import-title">Open PowerPoint</h2>
    <div class="slides-import-body">
      <p>Open a .pptx file as a new editable Slides project. Up to 32 MiB.</p>
      <p>Supported content includes text in the six widescreen layouts, speaker notes and hidden slides. Liris themes are preserved. Other themes use Paper.</p>
      <p>Use a deck with standard layout placeholders. Formatting, positioned objects, multimedia and transitions are outside the supported scope.</p>
      <p id="slides-import-status" role="status" hidden></p>
    </div>
    <footer class="slides-import-footer">
      <button id="slides-import-cancel" type="button">Cancel</button>
      <button id="slides-import-choose" type="button" class="cta">${icon('folder-open')}Choose PPTX…</button>
    </footer>
  </dialog>`
}

function syncSlidesImport(message) {
  const blocked=hasMediaImportDrafts()
  const status=$('#slides-import-status')
  status.textContent=blocked?'Save or discard your unsaved drafts before opening a new project.':message
  status.hidden=!status.textContent
  $('#slides-import-choose').disabled=blocked || slidesOpening
  $('#slides-import-cancel').disabled=slidesOpening
}

function openSlidesImport(control) {
  const dialog=$('#slides-import-dialog'), menu=$('#project-menu')
  if (dialog.open || busy || importing || drag) return
  slidesImportOpener=control
  if (menu.matches(':popover-open')) menu.hidePopover()
  syncSlidesImport('')
  dialog.showModal()
  const choose=$('#slides-import-choose')
  if (choose.disabled) $('#slides-import-cancel').focus()
  else choose.focus()
}

async function importSlidesPptx(event) {
  const input=event.currentTarget, file=input.files[0], dialog=$('#slides-import-dialog')
  input.value=''
  if (!file || slidesOpening) return
  if (!dialog.open) openSlidesImport()
  if (!dialog.open) return
  if (busy || importing || drag || hasMediaImportDrafts()) {
    syncSlidesImport('Finish the current edit and choose the file again.')
    return
  }
  if (!/\.pptx$/i.test(file.name) || !file.size || file.size>slidesPptxMaxBytes) {
    syncSlidesImport('Choose a nonempty .pptx file of at most 32 MiB.')
    return
  }
  slidesOpening=true
  importing=true
  syncSlidesImport('Opening '+file.name+'…')
  let message=''
  try {
    const created=await request('/import-pptx',{method:'POST',headers:{'Content-Type':slidesPptxType,'X-Liris-Filename':encodeURIComponent(file.name)},body:file})
    if (!/^\/projects\/[a-f0-9]{32}\/$/.test(created.url)) throw Error('Studio did not return a valid project.')
    if (hasMediaImportDrafts()) {
      message='The presentation is in Projects. Save or discard your current drafts before switching.'
      return
    }
    location.assign(created.url+'#workspace=docs&view=slides')
  } catch(error) {
    message=error.message || 'Could not open this PowerPoint file. Try opening another .pptx.'
  } finally {
    slidesOpening=false
    importing=false
    syncSlidesImport(message)
    if (message) $('#slides-import-choose').focus()
  }
}

function setupSlidesImport() {
  const dialog=$('#slides-import-dialog')
  const input=$('#open-pptx-file')
  input.addEventListener('change',importSlidesPptx)
  $('#slides-import-choose').addEventListener('click',()=>{
    if (!slidesOpening && !busy && !importing && !drag && !hasMediaImportDrafts()) input.click()
    else syncSlidesImport('Finish the current edit and try again.')
  })
  $('#slides-import-cancel').addEventListener('click',()=>{if (!slidesOpening) dialog.close()})
  dialog.addEventListener('cancel',event=>{if (slidesOpening) event.preventDefault()})
  dialog.addEventListener('close',()=>{
    const target=slidesImportOpener?.getClientRects().length?slidesImportOpener:
      ($('#slides-open-pptx')?.getClientRects().length?$('#slides-open-pptx'):$('.project-name'))
    target?.focus({preventScroll:true})
    slidesImportOpener=undefined
  })
}

const slideOutlineMaxBytes=1024*1024
let slideOutline
function slidesOutlineDialog() {
  return `<dialog id="slides-outline-dialog" aria-labelledby="slides-outline-title">
    <h2 id="slides-outline-title">Slides from an outline</h2>
    <div class="slides-outline-body">
      <p>Paste an outline or choose a UTF-8 .md or .txt file of up to 1 MiB. Preview before inserting slides.</p>
      <label>Outline<textarea id="slides-outline-text" rows="7" spellcheck="false" placeholder="# Project update&#10;- Milestones&#10;&#10;# Next steps"></textarea></label>
      <div class="slides-outline-source">
        <input id="slides-outline-file" type="file" accept=".md,.txt,text/markdown,text/plain" hidden>
        <button id="slides-outline-choose" type="button" aria-describedby="slides-outline-filename">Load file…</button>
        <span id="slides-outline-filename" class="muted"></span>
      </div>
      <div class="slides-outline-options">
        <label>Format<select id="slides-outline-format"><option value="auto">Auto detect</option><option value="markdown">Markdown</option><option value="text">Indented text</option></select></label>
        <label>Insert location<select id="slides-outline-after"><option value="">End of deck</option></select></label>
      </div>
      <p id="slides-outline-help" class="muted"></p>
      <section id="slides-outline-result" aria-label="Outline preview" hidden></section>
    </div>
    <p id="slides-outline-status" role="status" hidden></p>
    <footer class="slides-outline-footer">
      <button id="slides-outline-cancel" type="button">Cancel</button>
      <button id="slides-outline-preview" type="button">Preview</button>
      <button id="slides-outline-apply" type="button" class="cta" disabled>Insert slides</button>
    </footer>
  </dialog>`
}

window.addEventListener('beforeunload',event=>{
  if (!slideOutline?.text.trim()) return
  event.preventDefault()
  event.returnValue=''
})

function syncSlideOutline() {
  const state=slideOutline
  if (!state) return
  const {preview,after,anchor}=state, slides=deckSlides()
  const exists=!after||slides.some(slide=>slide.id===after)
  const stale=Boolean(state.stale || preview && preview.revision!==doc.revision)
  const conflict=preview?.slides.some(slide=>slideDrafts.has(slide.id))
  const status=$('#slides-outline-status'), location=$('#slides-outline-after')
  const anchorItem=slides.find(slide=>slide.id===anchor)
  const anchorLabel=anchorItem?slideExcerpt(slideLabel(anchorItem,slides.indexOf(anchorItem))):anchor
  const option=location.options[1]
  if (option) {
    option.textContent=anchorItem?'After '+anchorLabel:'After '+anchorLabel+' (removed)'
    option.disabled=!anchorItem
  }
  const message=state.message || (!exists?'The insertion slide was removed. Choose End of deck before previewing again.':
    stale?'The deck changed. Preview again before inserting.':
    conflict?'An imported ID matches an unsaved draft from a removed slide. Cancel and discard that draft before importing.':'')
  status.textContent=message
  status.hidden=!message
  $('#slides-outline-help').textContent=state.format==='text'?'Use an unindented title on its own line. Indent body lines with two spaces or a tab.':
    state.format==='markdown'?'Headings become slide titles. Content before the first heading is skipped, and list items become plain text.':
      'Uses Markdown headings when present. Otherwise, unindented lines are titles and lines indented by two spaces or a tab are body text.'
  $('#slides-outline-preview').disabled=Boolean(!state.text.trim() || !exists || state.read || state.file || state.saving)
  $('#slides-outline-apply').disabled=Boolean(!preview?.added || !exists || stale || conflict || state.read || state.file || state.saving)
  $('#slides-outline-apply').textContent=preview?.added===1?'Insert slide':preview?.added?`Insert ${preview.added} slides`:'Insert slides'
  $('#slides-outline-cancel').disabled=Boolean(state.saving)
  $('#slides-outline-choose').disabled=Boolean(state.saving)
  $('#slides-outline-filename').textContent=state.filename ?? ''
  for (const field of ['text','file','format','after']) $('#slides-outline-'+field).disabled=Boolean(state.saving)
}

function renderSlideOutlinePreview(preview) {
  const target=$('#slides-outline-result')
  target.hidden=!preview
  target.innerHTML=preview?`<h3>${preview.added} ${preview.added===1?'slide':'slides'} · ${preview.format==='markdown'?'Markdown':'Indented text'}</h3>
    <ol>${preview.slides.map(slide=>`<li><strong>${escape(slide.title || 'Untitled slide')}</strong>${slide.body?`<p>${escape(slide.body)}</p>`:''}</li>`).join('')}</ol>`:''
}

function invalidateSlideOutline(state) {
  state.read?.abort()
  state.read=undefined
  state.preview=undefined
  state.message=''
  state.stale=false
  renderSlideOutlinePreview(null)
}

function openSlideOutline(opener) {
  const dialog=$('#slides-outline-dialog'), slide=savedSlide()
  if (dialog.open || slideBusy || busy || drag) return
  slideOutline={text:'',format:'auto',after:'',anchor:slide?.id,opener}
  $('#slides-outline-text').value=''
  $('#slides-outline-file').value=''
  $('#slides-outline-format').value='auto'
  const locations=$('#slides-outline-after')
  locations.length=1
  if (slide) locations.add(new Option('',slide.id))
  locations.value=''
  renderSlideOutlinePreview(null)
  syncSlideOutline()
  dialog.showModal()
  $('#slides-outline-text').focus({preventScroll:true})
}

async function previewSlideOutline() {
  const state=slideOutline
  if (!state || state.read || state.file || state.saving || busy || !state.text.trim()) return
  if (new TextEncoder().encode(state.text).length>slideOutlineMaxBytes) {
    state.message='Keep the outline at or below 1 MiB of UTF-8 text.'
    syncSlideOutline()
    return
  }
  const refresh=state.stale || state.preview && state.preview.revision!==doc.revision
  invalidateSlideOutline(state)
  const controller=new AbortController()
  state.read=controller
  state.message='Preparing preview…'
  syncSlideOutline()
  try {
    if (refresh) await reloadState()
    if (slideOutline!==state || state.read!==controller) return
    if (state.after && !deckSlides().some(slide=>slide.id===state.after)) {
      state.message=''
      return
    }
    const revision=doc.revision
    const query={revision,text:state.text,format:state.format,...(state.after?{after:state.after}:{})}
    const response=await fetch(projectPrefix+'/preview-outline',{method:'POST',headers:{'Content-Type':'application/json'},
      signal:controller.signal,body:JSON.stringify(query)})
    const data=await response.json().catch(()=>null)
    if (slideOutline!==state || state.read!==controller) return
    if (response.status===409) {
      state.stale=true
      state.message=''
      return
    }
    if (!response.ok) throw Error(data?.error || `Could not preview the outline (HTTP ${response.status}).`)
    if (!data || data.revision!==revision || !Array.isArray(data.slides)) throw Error('Studio did not return a slide preview.')
    state.preview=data
    state.message=''
    renderSlideOutlinePreview(data)
    if (data.revision===doc.revision) $('#slides-outline-result').scrollIntoView({block:'nearest'})
  } catch(error) {
    if (!controller.signal.aborted && slideOutline===state && state.read===controller) state.message=error.message
  } finally {
    if (slideOutline===state && state.read===controller) {
      state.read=undefined
      syncSlideOutline()
    }
  }
}

async function insertSlideOutline() {
  const state=slideOutline, preview=state?.preview
  if (!preview?.added || state.stale || preview.revision!==doc.revision || state.read || state.file || state.saving ||
      preview.slides.some(slide=>slideDrafts.has(slide.id)) || mode!=='docs' || docsView!=='slides' || busy || drag) return
  state.saving=true
  state.message='Inserting slides…'
  syncSlideOutline()
  let error=''
  const change={op:'import_outline',text:state.text,format:state.format,...(state.after?{after:state.after}:{})}
  const saved=await apply([change],preview.revision,message=>{error=message})
  if (slideOutline!==state) return
  state.saving=false
  if (saved) {
    slideId=preview.slides[0]?.id ?? slideId
    slideMessage=`Inserted ${preview.added} ${preview.added===1?'slide':'slides'}.${slideDrafts.size?' Other slide drafts were kept.':''}`
    $('#slides-outline-dialog').close()
    if (mode==='docs' && docsView==='slides') {
      panels()
      updateRoute()
    }
  } else {
    state.stale=true
    state.message=error || 'Could not insert slides. Preview again before retrying.'
    syncSlideOutline()
  }
}

function setupSlideOutline() {
  const dialog=$('#slides-outline-dialog')
  $('#slides-outline-cancel').addEventListener('click',()=>{if(!slideOutline?.saving) dialog.close()})
  dialog.addEventListener('cancel',event=>{if (slideOutline?.saving) event.preventDefault()})
  dialog.addEventListener('close',()=>{
    const state=slideOutline
    state?.read?.abort()
    slideOutline=undefined
    const opener=state?.opener?.isConnected?state.opener:$('#slides-outline-open')
    opener?.focus({preventScroll:true})
  })
  $('#slides-outline-preview').addEventListener('click',previewSlideOutline)
  $('#slides-outline-apply').addEventListener('click',insertSlideOutline)
  for (const field of ['text','format','after']) $('#slides-outline-'+field).addEventListener('input',event=>{
    const state=slideOutline
    if (!state || state.saving) return
    if (field==='text') {state.file=undefined;state.filename=undefined}
    state[field]=event.target.value
    invalidateSlideOutline(state)
    syncSlideOutline()
  })
  $('#slides-outline-choose').addEventListener('click',()=>$('#slides-outline-file').click())
  $('#slides-outline-file').addEventListener('change',async event=>{
    const input=event.target, file=input.files[0], state=slideOutline
    input.value=''
    if (!file || !state || state.saving) return
    invalidateSlideOutline(state)
    state.file=file
    let message=''
    syncSlideOutline()
    try {
      if (!/\.(md|txt)$/i.test(file.name) || file.size>slideOutlineMaxBytes) throw Error('Choose a .md or .txt file at or below 1 MiB.')
      const bytes=await file.arrayBuffer()
      if (slideOutline!==state || state.file!==file) return
      try {state.text=new TextDecoder('utf-8',{fatal:true}).decode(bytes)}
      catch {throw Error('Choose a UTF-8 encoded text file.')}
      $('#slides-outline-text').value=state.text
      state.text=$('#slides-outline-text').value
      state.filename=file.name
      message='Loaded '+file.name+'. Preview to review the slides.'
    } catch(error) {message=error.message}
    finally {
      if (slideOutline===state && state.file===file) {
        state.file=undefined
        state.message=message
        syncSlideOutline()
      }
    }
  })
}

function slidesStage() {
  return `<div id="slides-stage" hidden>
    <header class="slides-tools">
      <button id="slides-new" type="button">${icon('plus')}New slide</button>
      <button id="slides-outline-open" type="button" aria-haspopup="dialog">From outline…</button>
      <label for="slides-theme">Theme</label><select id="slides-theme">${Object.entries(slideThemes).map(([value,label])=>`<option value="${value}">${label}</option>`).join('')}</select>
      <span class="spacer"></span>
      <button id="slides-export" type="button" aria-haspopup="dialog" aria-label="Export slides" title="Export slides">${icon('download')}<span>Export</span></button>
      <button id="slides-present" type="button" class="cta">${icon('play')}Present</button>
    </header>
    <p id="slides-status" role="status" hidden></p>
    <div class="slides-workspace">
      <nav id="slides-navigator" aria-label="Slides"></nav>
      <div id="slides-preview"></div>
      <div id="slides-inspector"></div>
    </div>
  </div>
  ${slidesExportDialog()}
  ${slidesImportDialog()}
  ${slidesOutlineDialog()}
  <dialog id="slides-present-dialog" aria-label="Slide presentation">
    <div id="slides-present-artwork" aria-live="polite"></div>
    <footer class="slides-present-tools">
      <button id="slides-present-prev" type="button" aria-label="Previous slide">${icon('chevron-left')}Previous</button>
      <output id="slides-present-count"></output>
      <button id="slides-present-next" type="button" aria-label="Next slide">Next${icon('chevron-right')}</button>
      <button id="slides-present-close" type="button">Exit</button>
    </footer>
  </dialog>
  <dialog id="slide-remove-dialog" aria-labelledby="slide-remove-title">
    <h2 id="slide-remove-title">Remove slide?</h2>
    <p id="slide-remove-caption"></p>
    <div class="slides-actions">
      <button id="slide-remove-cancel" type="button" autofocus>Cancel</button>
      <button id="slide-remove-confirm" type="button" class="cta">Remove slide</button>
    </div>
  </dialog>`
}

function nextSlideId() {
  const ids=new Set([...deckSlides().map(slide=>slide.id),...slideDrafts.keys()])
  let n=1
  while(ids.has('slide-'+n)) n++
  return 'slide-'+n
}

function updateSlidesPreview() {
  const saved=savedSlide(), target=$('#slides-preview')
  if (!saved) {
    target.innerHTML=deckSlides().length?'':'<div class="slides-empty"><h2>Start your presentation</h2><p>Add a slide, pick a theme and start writing.</p><div class="slides-empty-actions"><button type="button" class="cta" id="slides-empty-new">Add first slide</button><button type="button" id="slides-open-pptx" data-action="slides-open-pptx">Open PowerPoint…</button><button type="button" id="slides-outline-empty">From outline…</button></div></div>'
    return
  }
  const slide=draftSlide(saved), draft=slideDrafts.get(saved.id)
  const hiddenCopy=slide.layout==='blank' && slide.title || ['blank','title-only'].includes(slide.layout) && slide.body || slide.layout!=='two-column' && slide.secondary
  target.innerHTML=`<div class="slides-preview-frame">${slideArtwork(slide,deckTheme())}</div>
    <p class="slides-preview-caption">${slide.hidden?'Hidden in presentation':draft?'Unsaved preview':'Slide preview'}${hiddenCopy?' · Some text is hidden by this layout':''}</p>`
}

function slideEditor(saved,index,total) {
  const slide=draftSlide(saved), draft=slideDrafts.get(saved.id)
  const stale=draft && draft.revision!==doc.revision
  return `<form id="slide-editor">
    <h3>Slide ${index+1}</h3>
    <label>Layout<select id="slide-layout" data-slide-field="layout">${Object.entries(slideLayouts).map(([value,label])=>`<option value="${value}" ${slide.layout===value?'selected':''}>${label}</option>`).join('')}</select></label>
    <label>Title<textarea id="slide-title" data-slide-field="title" rows="1">${'\n'+escape(slide.title)}</textarea></label>
    <label>Body<textarea id="slide-body" data-slide-field="body" rows="3">${'\n'+escape(slide.body)}</textarea></label>
    <label ${slide.layout==='two-column'?'':'hidden'}>Right column<textarea id="slide-secondary" data-slide-field="secondary" rows="3">${'\n'+escape(slide.secondary)}</textarea></label>
    <label>Speaker notes<textarea id="slide-notes" data-slide-field="notes" rows="3">${'\n'+escape(slide.notes)}</textarea></label>
    <label class="slide-hidden-label"><input type="checkbox" id="slide-hidden" data-slide-field="hidden" ${slide.hidden?'checked':''}> Skip during presentation</label>
    <div class="slides-actions">
      <button id="slide-save" type="submit" class="cta" ${!draft||stale||slideBusy?'disabled':''}>Save slide</button>
      <button id="slide-discard" type="button" ${draft?'':'hidden'}>Discard draft</button>
    </div>
    ${stale?`<div class="slide-review"><strong>Project changed since editing</strong>
      <p>Review the latest saved values. Your draft keeps only the fields you changed.</p>
      <dl>${Object.keys(draft.fields).map(field=>`<dt>${escape(field==='secondary'?'Right column':field)}</dt><dd>${escape(String(saved[field]))}</dd>`).join('')}</dl>
      <button type="button" id="slide-review">Keep my draft</button></div>`:''}
    <div class="slides-actions slides-structure">
      <button type="button" id="slide-duplicate" ${total>=512||slideBusy?'disabled':''}>Duplicate</button>
      <button type="button" id="slide-up" aria-label="Move slide earlier" title="Move slide earlier" ${index<=0||slideBusy?'disabled':''}>Earlier</button>
      <button type="button" id="slide-down" aria-label="Move slide later" title="Move slide later" ${index>=total-1||slideBusy?'disabled':''}>Later</button>
      <button type="button" id="slide-remove">Remove…</button>
      <button type="button" id="slide-export-image" aria-haspopup="dialog">Export image…</button>
    </div>
  </form>`
}

function renderSlides(left,right) {
  left.replaceChildren()
  right.replaceChildren()
  const slides=deckSlides(), ids=new Set(slides.map(slide=>slide.id))
  if (!ids.has(slideId) && !slideDrafts.has(slideId)) slideId=slides[0]?.id ?? ''
  const current=savedSlide(), index=slides.indexOf(current)
  const active=document.activeElement, focusId=active?.closest('#slides-stage')?active.id:''
  const selection=focusId && 'selectionStart' in active?[active.selectionStart,active.selectionEnd,active.selectionDirection]:null
  const nav=$('#slides-navigator'), scroll=[nav.scrollLeft,nav.scrollTop]
  nav.innerHTML=slides.map((slide,i)=>`<button type="button" class="slide-nav-item" id="slide-nav-${i}" data-slide-id="${escape(slide.id)}" aria-pressed="${slide.id===slideId}">
    <span class="slide-thumb">${slideArtwork(slide,deckTheme(),true)}</span>
    <span class="slide-nav-label"><b>${i+1}</b><span>${escape(slideExcerpt(slideLabel(slide,i)))}</span>
      ${slide.hidden?'<small>Hidden</small>':''}${slideDrafts.has(slide.id)?'<small>Draft</small>':''}</span></button>`).join('')
  const orphanIds=[...slideDrafts.keys()].filter(id=>!ids.has(id))
  nav.hidden=!slides.length
  nav.scrollLeft=scroll[0]
  nav.scrollTop=scroll[1]
  $('#slides-inspector').innerHTML=(current?slideEditor(current,index,slides.length):'')+
    (orphanIds.length?`<section class="slide-review"><strong>Slides removed while editing</strong>
      ${orphanIds.map(id=>`<details><summary>${escape(id)}</summary><dl>${Object.entries(slideDrafts.get(id).fields).map(([field,value])=>`<dt>${escape(field)}</dt><dd>${escape(String(value))}</dd>`).join('')}</dl>
        <button type="button" data-slide-drop="${escape(id)}">Discard removed slide draft</button></details>`).join('')}</section>`:'')
  $('#slides-inspector').hidden=!current&&!orphanIds.length
  $('#slides-theme').value=deckTheme()
  $('#slides-theme').disabled=slideBusy || busy
  $('#slides-new').disabled=slideBusy || busy || slides.length>=512
  $('#slides-present').disabled=!slides.some(slide=>!slide.hidden)
  syncSlidesExport()
  syncSlideOutline()
  updateSlidesPreview()
  updateSlidesStatus()
  const control=active?.dataset.slideId ? [...nav.children].find(item=>item.dataset.slideId===active.dataset.slideId) : focusId&&document.getElementById(focusId)
  if (control) {
    control.focus({preventScroll:true})
    if (selection && selection[0]!==null) control.setSelectionRange(...selection)
  }
}

function updateSlidesStatus() {
  const status=$('#slides-status')
  status.textContent=slideMessage || (slideDrafts.size?`${slideDrafts.size} unsaved ${slideDrafts.size===1?'draft':'drafts'}. Present uses saved slides.`:'')
  status.hidden=!status.textContent
}

async function applySlide(change,revision=doc.revision,onSave) {
  if (mode!=='docs' || docsView!=='slides' || slideBusy || busy || drag) return
  slideBusy=true
  slideMessage='Saving…'
  $('#slide-editor')?.querySelectorAll('input,textarea,select,button').forEach(control=>{control.disabled=true})
  $('#slides-theme').disabled=true
  $('#slides-new').disabled=true
  updateSlidesStatus()
  try {
    let error=''
    if (await apply([change],revision,message=>{error=message})) {
      slideMessage=''
      onSave?.()
    } else slideMessage=error || 'Could not save the slide.'
  } finally {
    slideBusy=false
    if (mode==='docs' && docsView==='slides') {
      panels()
      updateRoute()
    }
  }
}

function recordSlideInput(input) {
  const field=input.dataset.slideField, saved=savedSlide()
  if (!field || !saved || slideBusy) return
  const draft=slideDrafts.get(saved.id) ?? {revision:doc.revision,fields:{}}
  const value=field==='hidden'?input.checked:input.value
  if (value===saved[field] && draft.revision===doc.revision) delete draft.fields[field]
  else draft.fields[field]=value
  if (Object.keys(draft.fields).length) slideDrafts.set(saved.id,draft)
  else slideDrafts.delete(saved.id)
  $('#slide-save').disabled=!slideDrafts.has(saved.id)||draft.revision!==doc.revision
  $('#slide-discard').hidden=!slideDrafts.has(saved.id)
  if (field==='layout') $('#slide-secondary').closest('label').hidden=value!=='two-column'
  slideMessage=''
  updateSlidesStatus()
  if (field!=='notes') updateSlidesPreview()
}

function saveSlideDraft() {
  const saved=savedSlide(), draft=slideDrafts.get(saved?.id)
  if (!draft || draft.revision!==doc.revision) return
  const encoder=new TextEncoder()
  for (const [field,limit] of Object.entries(slideTextLimits)) {
    const value=draft.fields[field]
    if (value!==undefined && encoder.encode(value).length>limit) {
      slideMessage=`${field==='secondary'?'Right column':field[0].toUpperCase()+field.slice(1)} must be at most ${limit===1024?'1 KiB':'64 KiB'} in UTF-8.`
      updateSlidesStatus()
      return
    }
  }
  applySlide({op:'set_slide',id:saved.id,...draft.fields},draft.revision,()=>slideDrafts.delete(saved.id))
}

function presentSlide(step=0) {
  const session=slidePresentation
  if (!session) return
  session.index=Math.max(0,Math.min(session.slides.length-1,session.index+step))
  $('#slides-present-artwork').innerHTML=slideArtwork(session.slides[session.index],session.theme)
  $('#slides-present-count').textContent=`${session.index+1} / ${session.slides.length}`
  $('#slides-present-prev').disabled=session.index===0
  $('#slides-present-next').disabled=session.index===session.slides.length-1
}

function setupSlides() {
  const stage=$('#slides-stage'), dialog=$('#slides-present-dialog'), remove=$('#slide-remove-dialog')
  stage.addEventListener('input',event=>recordSlideInput(event.target))
  stage.addEventListener('submit',event=>{if(event.target.matches('#slide-editor')) {event.preventDefault();saveSlideDraft()}})
  setupSlidesExport()
  setupSlidesImport()
  setupSlideOutline()
  $('#slides-theme').addEventListener('change',event=>applySlide({op:'set_slide_theme',theme:event.target.value}))
  stage.addEventListener('keydown',event=>{
    if (!event.isComposing && (event.ctrlKey || event.metaKey) && event.key.toLowerCase()==='s') {
      event.preventDefault()
      saveSlideDraft()
    }
    const item=event.target.closest('.slide-nav-item'), direction={ArrowUp:-1,ArrowLeft:-1,ArrowDown:1,ArrowRight:1}[event.key]
    if (item && direction) {
      event.preventDefault()
      const neighbor=direction<0?item.previousElementSibling:item.nextElementSibling
      if (neighbor) {
        neighbor.click()
        document.getElementById(neighbor.id)?.focus()
      }
    }
  })
  stage.addEventListener('click',event=>{
    const button=event.target.closest('button')
    if (!button || slideBusy) return
    const saved=savedSlide(), slides=deckSlides(), index=slides.indexOf(saved)
    if (button.dataset.slideId) {
      slideId=button.dataset.slideId
      slideMessage=''
      panels()
      updateRoute()
    } else if (button.dataset.slideDrop) {
      slideDrafts.delete(button.dataset.slideDrop)
      panels()
      updateRoute()
    } else if (button.id==='slides-new' || button.id==='slides-empty-new') {
      if (slides.length>=512) return
      const id=nextSlideId()
      applySlide({op:'add_slide',id,layout:slides.length?'content':'title'},doc.revision,()=>{slideId=id}).then(()=>$('#slide-title')?.focus())
    } else if (['slides-outline-open','slides-outline-empty'].includes(button.id)) {
      openSlideOutline(button)
    } else if (saved && button.id==='slide-export-image') {
      openSlidesExport(button,'image')
    } else if (button.id==='slides-present') {
      const visible=slides.filter(item=>!item.hidden)
      if (!visible.length) return
      const start=visible.findIndex(item=>item.id===slideId)
      slidePresentation={slides:visible,theme:deckTheme(),index:Math.max(0,start)}
      presentSlide()
      dialog.showModal()
      $('#slides-present-close').focus()
    } else if (saved && button.id==='slide-discard') {
      slideDrafts.delete(saved.id)
      slideMessage=''
      panels()
      $('#slide-title')?.focus()
    } else if (saved && button.id==='slide-review') {
      const draft=slideDrafts.get(saved.id)
      if (draft) draft.revision=doc.revision
      panels()
      $('#slide-save')?.focus()
    } else if (saved && button.id==='slide-duplicate') {
      const newId=nextSlideId()
      applySlide({op:'duplicate_slide',id:saved.id,new_id:newId},doc.revision,()=>{slideId=newId})
    } else if (saved && ['slide-up','slide-down'].includes(button.id)) {
      applySlide({op:'move_slide',id:saved.id,index:index+(button.id==='slide-up'?-1:1)})
    } else if (saved && button.id==='slide-remove') {
      slideRemoval={id:saved.id,index,revision:doc.revision}
      $('#slide-remove-caption').textContent=`Remove “${slideLabel(saved,index)}”?${slideDrafts.has(saved.id)?' Its unsaved draft will also be discarded.':''} Undo restores the saved slide.`
      remove.showModal()
    }
  })
  $('#slide-remove-cancel').addEventListener('click',()=>remove.close())
  $('#slide-remove-confirm').addEventListener('click',()=>{
    const removal=slideRemoval
    remove.close()
    if (!removal || removal.revision!==doc.revision) {
      slideMessage='The project changed. Review the slide before removing it.'
      updateSlidesStatus()
      return
    }
    applySlide({op:'remove_slide',id:removal.id},removal.revision,()=>{
      slideDrafts.delete(removal.id)
      const slides=deckSlides()
      slideId=slides[Math.min(removal.index,slides.length-1)]?.id ?? ''
    })
  })
  remove.addEventListener('close',()=>{slideRemoval=undefined})
  $('#slides-present-prev').addEventListener('click',()=>presentSlide(-1))
  $('#slides-present-next').addEventListener('click',()=>presentSlide(1))
  $('#slides-present-close').addEventListener('click',()=>dialog.close())
  dialog.addEventListener('close',()=>{
    slidePresentation=undefined
    $('#slides-present-artwork').replaceChildren()
    $('#slides-present')?.focus()
  })
  dialog.addEventListener('keydown',event=>{
    if (event.target.tagName==='BUTTON' && event.key===' ') return
    const step={ArrowRight:1,ArrowDown:1,PageDown:1,' ':1,ArrowLeft:-1,ArrowUp:-1,PageUp:-1,Home:-512,End:512}[event.key]
    if (step) {
      event.preventDefault()
      presentSlide(step)
    }
  })
}

function docsStage() {
  return `<section id="docs-stage" aria-label="Docs workspace" hidden>
    <div id="docs-views" role="group" aria-label="Docs views">
      <button type="button" data-action="docs-view:document" aria-pressed="true">${icon('file-text')}Document</button>
      <button type="button" data-action="docs-view:sheets" aria-pressed="false">${icon('grid-2x2')}Sheets</button>
      <button type="button" data-action="docs-view:slides" aria-pressed="false">${icon('monitor')}Slides</button>
      <span class="spacer"></span>
      <div id="sheet-file-tools" hidden>
        <button type="button" id="sheet-add-toolbar" data-action="sheet-attach">${icon('plus')}Add from file…</button>
        <button type="button" id="sheet-open-toolbar" data-action="sheet-open-delimited">${icon('folder-open')}Open as new project…</button>
      </div>
    </div>
    <div id="document-editor">
    <div class="docs-toolbar"><div class="docs-status">
      <span id="docs-state" role="status">Saved</span>
      <span id="docs-hint">Enter starts a new paragraph · Ctrl/⌘+S saves</span></div>
      <button type="button" id="merge-toggle" data-action="merge-toggle" aria-controls="merge-panel" aria-expanded="false">Mail merge</button>
      <button type="button" data-action="docs-discard" id="docs-discard" hidden>Discard draft</button>
      <button type="button" class="cta" data-action="docs-save" id="docs-save">Save draft</button>
    </div>
    <div id="docs-format" role="group" aria-label="Inline formatting" hidden>
      ${docsMarks.map((mark, index) => `<button type="button" data-action="docs-format:${mark}" aria-label="${docsMarkLabels[mark]}"
        title="${docsMarkLabels[mark]} · ${['Ctrl/⌘+B', 'Ctrl/⌘+I', 'Ctrl/⌘+U', 'Alt+Shift+5'][index]}" aria-pressed="false"><span class="doc-${mark}">${['B', 'I', 'U', 'S'][index]}</span></button>`).join('')}
      <button type="button" data-action="docs-format:clear" aria-label="Clear inline formatting" title="Clear inline formatting">Clear</button>
      <span class="spacer"></span>
      <small id="docs-format-hint" class="muted"></small>
      <button type="button" id="docs-preview" data-action="docs-preview" aria-pressed="false">Preview</button>
    </div>
    <p id="docs-message" role="alert" hidden></p>
    <aside id="docs-conflict" hidden aria-label="Revision conflict">
      <strong>Project changed since this draft began</strong>
      <p>Saved paragraph <span id="docs-saved-style"></span></p>
      <div id="docs-saved-text"></div>
      <button type="button" data-action="docs-review" id="docs-review"></button>
    </aside>
    <div id="document-body">
      <div class="docs-scroll"><article id="docs-paper" aria-label="Document page"></article></div>
      ${docsMergePanel()}
    </div>
    </div>
    ${sheetStage()}
    ${slidesStage()}
    ${sheetAttachmentDialog()}
  </section>`
}

const meshFields = ['x', 'y', 'z', 'rotate_x', 'rotate_y', 'rotate_z', 'scale']
const meshLabels = {x: 'Position X', y: 'Position Y', z: 'Position Z', rotate_x: 'Rotation X', rotate_y: 'Rotation Y', rotate_z: 'Rotation Z', scale: 'Uniform scale'}
const meshMaxBytes = 8 * 1024 * 1024
const meshColors = [[.58,.77,.86], [.85,.64,.44], [.66,.67,.86], [.44,.78,.71], [.85,.55,.62]]
function sculptMaterialColor(index) {
  const color=doc?.sculpt?.material_colors?.[index]
  if (Array.isArray(color) && color.length===3 && color.every(value=>Number.isFinite(value) && value>=0 && value<=1))
    return color.map(value=>value<=.0031308 ? 12.92*value : 1.055*value**(1/2.4)-.055)
  return meshColors[index % meshColors.length]
}
const meshNumber = new Intl.NumberFormat(undefined, {maximumSignificantDigits: 5})
const meshCount = new Intl.NumberFormat()
const meshPercent = new Intl.NumberFormat(undefined, {style: 'percent', maximumFractionDigits: 2})
let sculptGeometry, sculptLoad, sculptDownload, sculptPlace, sculptDraft, sculptError = '', sculptReadError = ''
let sculptModelMessage=''
let sculptProjection = 'ortho', sculptPngDownload, sculptPngError = '', sculptPngSize
let sculptView = 'shaded', sculptFrame, sculptFrameAsset, sculptRaf = 0, sculptGpu
const sculptCamera = {azimuth: .63, elevation: .38, zoom: 1, uvZoom: 1}
const sculptPointers = new Map()
const sculptHalfFov = 20 * Math.PI / 180
const sculptPerspectiveDistance = 1.1 / Math.sin(sculptHalfFov)
const sculptNear = .05
const sculptFar = 16

window.addEventListener('beforeunload', event => {
  if (!sculptDraft) return
  event.preventDefault()
  event.returnValue = true
})

function sculptStage() {
  return `<section id="sculpt-stage" aria-label="Sculpt workspace" hidden>
    <header class="sculpt-bar">
      <div class="sculpt-modes" role="group" aria-label="Viewport display">
        <button type="button" data-action="sculpt-view:shaded" aria-pressed="true">Shaded</button>
        <button type="button" data-action="sculpt-view:color" aria-pressed="false">Color</button>
        <button type="button" data-action="sculpt-view:wire" aria-pressed="false">Wireframe</button>
        <button type="button" data-action="sculpt-view:uv" aria-pressed="false">UV</button>
      </div>
      <div class="ctrl" role="group" aria-label="Viewport controls">
        <button type="button" class="sculpt-projection" data-action="sculpt-projection" aria-label="Perspective projection"
          title="Toggle perspective projection" aria-pressed="false">${icon('axis-3d')}<span>Perspective</span></button>
        ${button('sculpt-zoom:out', 'zoom-out', 'Zoom out')}
        ${button('sculpt-zoom:in', 'zoom-in', 'Zoom in')}
        ${button('sculpt-fit', 'maximize-2', 'Fit mesh')}
      </div>
    </header>
    <div class="sculpt-display">
      <div id="sculpt-viewport" tabindex="0" role="group" aria-label="Mesh viewport" aria-describedby="sculpt-hint" hidden>
        <canvas id="sculpt-gl" aria-hidden="true"></canvas>
        <canvas id="sculpt-cpu" aria-hidden="true" hidden></canvas>
        <svg id="sculpt-axis" aria-hidden="true" viewBox="0 0 72 72">
          ${['X', 'Y', 'Z'].map((axis, i) => `<g class="sculpt-axis-${i}"><line x1="36" y1="36"></line><text>${axis}</text></g>`).join('')}
        </svg>
      </div>
      <div class="sculpt-empty" id="sculpt-empty" hidden>
        ${icon('boxes')}<h2>No mesh in this project</h2>
        <p>Open an OBJ or GLB as a new project, or place it in this project.</p>
        <div class="sculpt-empty-actions">
          <button type="button" data-action="sculpt-open">${icon('folder-open')}Open mesh…</button>
          <button type="button" class="cta" data-action="sculpt-place">${icon('plus')}Place mesh…</button>
        </div>
        <details class="sculpt-import-scope"><summary>Supported GLB files</summary>
          <p>Self-contained binary glTF 2.0 with one static triangle mesh and no node transforms or external resources. Embedded base-color PNGs become tile 1001. Other material channels are omitted.</p>
        </details>
      </div>
      <div class="sculpt-empty" id="sculpt-loading" hidden>
        <p id="sculpt-load-message" role="status">Loading mesh…</p>
        <button type="button" data-action="sculpt-retry" id="sculpt-retry" hidden>Retry preview</button>
      </div>
      <p id="sculpt-hint" hidden></p>
    </div>
    <p class="sculpt-error" id="sculpt-error" role="alert" hidden></p>
  </section>`
}

const sculptPngMaxDimension = 4096
const sculptPngMaxPixels = 4194304

function sculptPngPopover() {
  return `<section id="sculpt-png-export" role="dialog" popover aria-labelledby="sculpt-png-heading">
    <h2 id="sculpt-png-heading">Export mesh PNG</h2>
    <p id="sculpt-png-camera" class="muted"></p>
    <form id="sculpt-png-form">
      <div class="sculpt-png-dimensions">
        <label for="sculpt-png-width">Width (px)<input type="number" id="sculpt-png-width" min="1" max="4096" step="1" required autofocus></label>
        <label for="sculpt-png-height">Height (px)<input type="number" id="sculpt-png-height" min="1" max="${sculptTextureDimensions.side}" step="1" required></label>
      </div>
      <div class="sculpt-png-field">
        <label for="sculpt-png-background">Background</label>
        <select id="sculpt-png-background"><option value="transparent">Transparent</option><option value="solid">Solid color</option></select>
      </div>
      <div class="sculpt-png-field" id="sculpt-png-color" hidden>
        <label for="sculpt-png-hex">Color</label>
        <div class="png-color">
          <input type="color" id="sculpt-png-picker" value="#20242d" aria-label="Pick background color">
          <input type="text" id="sculpt-png-hex" value="#20242D" pattern="#[0-9A-Fa-f]{6}" aria-label="Hex background color"
            maxlength="7" spellcheck="false" required disabled>
        </div>
      </div>
      <p class="muted">Uses the saved mesh and current view. Viewport guides are omitted.</p>
      <p id="sculpt-png-error" role="alert" hidden></p>
      <p id="sculpt-png-status" class="muted" role="status" hidden>Rendering PNG…</p>
      <div class="sculpt-png-actions">
        <button class="cta" id="sculpt-png-download" type="submit">${icon('download')}Download PNG</button>
        <button id="sculpt-png-cancel" type="button" hidden>Cancel</button>
      </div>
    </form>
  </section>`
}

function sculptPngDimensions() {
  const viewport = $('#sculpt-viewport')
  const width = viewport.clientWidth || 960, height = viewport.clientHeight || 720
  const scale = Math.min(1, sculptPngMaxDimension / width, sculptPngMaxDimension / height, Math.sqrt(sculptPngMaxPixels / (width * height)))
  const aspect = width / height
  if (sculptPngSize && Math.abs(sculptPngSize.aspect / aspect - 1) <= .02) return sculptPngSize
  sculptPngSize = null
  return {width: Math.max(1, Math.floor(width * scale)), height: Math.max(1, Math.floor(height * scale)), aspect}
}

function validSculptPngAxis(value) {
  return Number.isInteger(value) && value >= 1 && value <= sculptPngMaxDimension
}

function sculptCameraOptions() {
  const uv = sculptView === 'uv'
  return {
    view: sculptView, projection: uv ? 'ortho' : sculptProjection,
    yaw: sculptCamera.azimuth * 180 / Math.PI, pitch: sculptCamera.elevation * 180 / Math.PI,
    zoom: uv ? sculptCamera.uvZoom : sculptCamera.zoom,
  }
}

function sculptPngOptions(useForm = false) {
  const dimensions = sculptPngDimensions()
  const width = useForm ? $('#sculpt-png-width').valueAsNumber : dimensions.width
  const height = useForm ? $('#sculpt-png-height').valueAsNumber : dimensions.height
  const background = $('#sculpt-png-background').value === 'solid' ? $('#sculpt-png-hex').value : 'transparent'
  return {width, height, ...sculptCameraOptions(), background: /^#[0-9a-f]{6}$/i.test(background) ? background : 'transparent'}
}

function syncSculptPngFields() {
  const form = $('#sculpt-png-form')
  const {width, height, view, projection, zoom} = sculptPngOptions(true)
  const sizeOK = [width, height].every(validSculptPngAxis)
  const solid = $('#sculpt-png-background').value === 'solid'
  const warning = !sizeOK ? 'Enter whole dimensions from 1 to 4,096 px.'
    : width * height > sculptPngMaxPixels ? 'The image can contain up to 4,194,304 pixels.'
      : solid && !/^#[0-9a-f]{6}$/i.test($('#sculpt-png-hex').value) ? 'Enter a color in #RRGGBB format.' : ''
  $('#sculpt-png-color').hidden = !solid
  $('#sculpt-png-hex').disabled = !solid
  const message = warning || sculptPngError
  $('#sculpt-png-error').hidden = !message
  $('#sculpt-png-error').textContent = message
  $('#sculpt-png-download').disabled = Boolean(warning) || !!sculptDownload || !doc.sculpt || !form.checkValidity()
  const name = {shaded: 'Shaded', color: 'Color', wire: 'Wireframe', uv: 'UV'}[view]
  const projectionName = projection === 'perspective' ? 'Perspective' : 'Orthographic'
  $('#sculpt-png-camera').textContent = `${name}${view === 'uv' ? '' : ' · ' + projectionName} · ${meshNumber.format(zoom)}× zoom`
}

function setupSculptPng() {
  const popover = $('#sculpt-png-export')
  const width = $('#sculpt-png-width'), height = $('#sculpt-png-height')
  const picker = $('#sculpt-png-picker'), hex = $('#sculpt-png-hex')
  const changed = () => { sculptPngError = ''; syncSculptPngFields() }
  popover.addEventListener('beforetoggle', event => {
    if (event.newState === 'open') {
      const dimensions = sculptPngDimensions()
      width.value = dimensions.width
      height.value = dimensions.height
      changed()
    }
  })
  $('#sculpt-png-form').addEventListener('submit', exportSculptPng)
  $('#sculpt-png-cancel').addEventListener('click', () => sculptPngDownload?.abort())
  $('#sculpt-png-background').addEventListener('input', changed)
  for (const field of [width, height]) field.addEventListener('input', () => {
    const w = width.valueAsNumber, h = height.valueAsNumber
    if (validSculptPngAxis(w) && validSculptPngAxis(h) && w * h <= sculptPngMaxPixels) {
      sculptPngSize = {width: w, height: h, aspect: sculptPngDimensions().aspect}
    } else sculptPngSize = null
    changed()
  })
  picker.addEventListener('input', () => {
    hex.value = picker.value.toUpperCase()
    changed()
  })
  hex.addEventListener('input', () => {
    if (/^#[0-9a-f]{6}$/i.test(hex.value)) picker.value = hex.value
    changed()
  })
}

async function exportSculptPng(event) {
  event.preventDefault()
  if (mode !== 'sculpt' || !doc.sculpt || sculptDownload || $('#sculpt-png-download').disabled) return
  const options = sculptPngOptions(true)
  const controller = new AbortController()
  sculptDownload = sculptPngDownload = controller
  sculptPngError = ''
  $('#sculpt-png-status').hidden = $('#sculpt-png-cancel').hidden = false
  syncSculptStage()
  let downloaded = false
  try {
    const query = new URLSearchParams({revision: doc.revision, ...options})
    const response = await fetch(`${projectPrefix}/sculpt.png?${query}`, {signal: controller.signal})
    if (!response.ok) await jsonReply(response)
    if (response.headers.get('Content-Type')?.split(';')[0] !== 'image/png') throw new Error('Studio did not return a PNG image.')
    const blob = await response.blob()
    if (controller.signal.aborted || mode !== 'sculpt') return
    saveDownload(blob, project.filename.replace(/\.svg$/i, '') + '.png')
    downloaded = true
    const popover = $('#sculpt-png-export')
    if (popover.matches(':popover-open')) popover.hidePopover()
  } catch (error) {
    if (!controller.signal.aborted) {
      sculptPngError = error.message || 'Could not render the mesh PNG.'
      if (!$('#sculpt-png-export').matches(':popover-open')) setSculptError(sculptPngError)
    }
  } finally {
    if (sculptDownload === controller) sculptDownload = null
    if (sculptPngDownload === controller) sculptPngDownload = null
    const cancelFocused = document.activeElement === $('#sculpt-png-cancel')
    $('#sculpt-png-status').hidden = $('#sculpt-png-cancel').hidden = true
    if (mode === 'sculpt') {
      syncSculptStage()
      if (downloaded) $('#sculpt-png-settings').focus({preventScroll: true})
      else if (cancelFocused) $('#sculpt-png-download').focus({preventScroll: true})
    }
  }
}

function sculptSummary() {
  const mesh = doc.sculpt, summary = mesh?.summary
  if (!summary) return '<div class="block"><p class="muted">Open or place an OBJ or GLB to inspect its geometry.</p></div>'
  const {vertices, triangles, materials, bounds, uv_tiles: tiles, overlap_ratio: overlap} = summary
  const dimensions = bounds.max.map((value, index) => meshNumber.format(value - bounds.min[index])).join(' × ')
  return `<div class="sculpt-summary block"><div class="sculpt-mesh-title">${icon('boxes')}<strong>Mesh</strong></div>
    <dl><div><dt>Vertices</dt><dd>${meshCount.format(vertices)}</dd></div><div><dt>Triangles</dt><dd>${meshCount.format(triangles)}</dd></div>
      <div class="sculpt-dimensions"><dt>Bounds</dt><dd>${escape(dimensions)}</dd></div><div><dt>Materials</dt><dd>${meshCount.format(materials.length)}</dd></div></dl>
    ${materials.length ? `<details ${materials.length <= 5 ? 'open' : ''}><summary>Material names</summary><ul>${materials.map((name, index) => {
      const rgb = sculptMaterialColor(index).map(value => Math.round(255 * value)).join(',')
      return `<li><i style="--material:rgb(${rgb})"></i>${escape(name)}</li>`
    }).join('')}</ul></details>` : ''}
  </div>
  <div class="sculpt-summary block"><h3>UV layout</h3>
    <dl><div><dt>Mapping</dt><dd>${summary.uv_generated ? 'Generated' : 'From source'}</dd></div>
      <div><dt>Outside base tile</dt><dd>${meshCount.format(summary.uv_out_of_range)}</dd></div>
      <div><dt>Zero-area triangles</dt><dd>${meshCount.format(summary.zero_area_uv_triangles)}</dd></div>
      <div><dt>Overlap</dt><dd>${overlap == null ? 'Unavailable' : escape(meshPercent.format(overlap))}</dd></div></dl>
    <p class="sculpt-tiles"><strong>Tiles</strong> ${tiles.length ? escape(tiles.join(', ')) : 'None'}</p>
  </div>`
}

function sculptInspector() {
  const draft = sculptDraft, mesh = doc.sculpt
  if (!mesh && !draft) return '<div class="block"><p class="muted">Mesh transforms appear after you add an OBJ.</p></div>'
  const stale = draft && (draft.revision !== doc.revision || draft.asset !== mesh?.asset)
  const differentMesh = draft && draft.asset !== mesh?.asset
  const field = id => `<label for="sculpt-${id}"><span>${id.split('_').at(-1).toUpperCase()}</span>
    <input type="number" id="sculpt-${id}" name="${id}" step="any" required inputmode="decimal"
      aria-label="${meshLabels[id]}" value="${escape(draft?.fields[id] ?? mesh?.transform[id] ?? '')}"></label>`
  return `<form id="sculpt-transform" class="block">
    <fieldset ${differentMesh ? 'disabled' : ''}><legend>Position</legend><div class="sculpt-triple">${meshFields.slice(0,3).map(field).join('')}</div></fieldset>
    <fieldset ${differentMesh ? 'disabled' : ''}><legend>Rotation (degrees)</legend><div class="sculpt-triple">${meshFields.slice(3,6).map(field).join('')}</div></fieldset>
    <label class="sculpt-scale" for="sculpt-scale">Uniform scale<input type="number" id="sculpt-scale" name="scale"
      step="any" required inputmode="decimal" value="${escape(draft?.fields.scale ?? mesh?.transform.scale ?? '')}" ${differentMesh ? 'disabled' : ''}></label>
    ${stale ? `<div class="sculpt-conflict" role="status">
      <strong>${differentMesh ? 'The mesh changed' : 'A newer revision was saved'}</strong>
      ${differentMesh ? '<p>Discard this draft to edit the current mesh.</p>' :
        `<dl>${Object.keys(draft.fields).map(id => `<div><dt>${meshLabels[id]}</dt><dd>${escape(mesh.transform[id])}</dd></div>`).join('')}</dl>
         <p>These are the saved values for your edited fields.</p><button type="button" data-action="sculpt-review">Review and keep draft</button>`}
    </div>` : ''}
    <div class="sculpt-form-actions"><button type="submit" class="cta" aria-label="Apply mesh transform" ${!draft || stale || busy ? 'disabled' : ''}>Apply</button>
      <button type="button" data-action="sculpt-discard" ${draft ? '' : 'hidden'}>Discard</button></div>
  </form>
  ${mesh ? `<div class="block"><button type="button" class="sculpt-remove" data-action="sculpt-remove" ${draft ? 'disabled' : ''}>${icon('trash-2')}Remove mesh</button></div>` : ''}`
}

let sculptInspectorTab = 'transform', sculptMaterial = 0, sculptTile, sculptTexturePlacement, sculptTextureBusy = false
let sculptTextureNote = ''
const sculptTextures = () => doc.sculpt?.textures || []

function sculptTextureSlot() {
  const mesh = doc.sculpt
  const materials = mesh?.summary.materials || []
  if (sculptMaterial >= materials.length) sculptMaterial = 0
  const tiles = mesh?.material_tiles?.[sculptMaterial] || []
  if (!tiles.includes(sculptTile)) sculptTile = tiles[0]
  const material = materials[sculptMaterial]
  const texture = sculptTextures().find(item => item.material === material && item.tile === sculptTile)
  return {materials, material, tiles, tile: sculptTile, texture}
}

function sculptTextureInspector() {
  if (!doc.sculpt) return '<div class="block"><p class="muted">Open or place an OBJ to add material textures.</p></div>'
  const {materials, tiles, tile, texture} = sculptTextureSlot()
  const url = pngAssetPath(texture?.asset)
  const blocked = busy || sculptTextureBusy
  return `<section class="block sculpt-texture-inspector" aria-label="Material texture">
    <label for="sculpt-texture-material">Material</label>
    <select id="sculpt-texture-material">${materials.map((name, index) =>
      `<option value="${index}" ${index === sculptMaterial ? 'selected' : ''}>${escape(name)}</option>`).join('')}</select>
    <label for="sculpt-texture-tile">UV tile</label>
    <select id="sculpt-texture-tile" ${tiles.length ? '' : 'disabled'}>${tiles.length ? tiles.map(id =>
      `<option value="${id}" ${id === tile ? 'selected' : ''}>${id}${sculptTextures().some(t => t.material === materials[sculptMaterial] && t.tile === id) ? ' · PNG' : ''}</option>`).join('') : '<option>No occupied tiles</option>'}</select>
    ${tiles.length ? `<div class="sculpt-texture-preview">
      ${url ? `<img src="${url}" alt="Texture thumbnail for tile ${tile}"><strong>${texture.width} × ${texture.height} px</strong>`
        : `<span class="sculpt-texture-swatch" style="--slot-color:rgb(${sculptMaterialColor(sculptMaterial).map(value => Math.round(value * 255)).join(',')})"></span>
          <strong>Default material color</strong>`}
    </div>` : '<p class="muted">This material needs UV area in a standard tile to use a PNG.</p>'}
    <div class="sculpt-texture-actions">
      ${tile != null ? texture
        ? `<button type="button" class="cta" id="sculpt-texture-paint" data-action="sculpt-texture-paint" ${blocked ? 'disabled' : ''}>${icon('brush')}Paint texture</button>`
        : `<button type="button" class="cta" id="sculpt-texture-create" data-action="sculpt-texture-create" ${blocked ? 'disabled' : ''}>${icon('plus')}Create texture</button>` : ''}
      <button type="button" class="cta sculpt-texture-file-button" data-action="sculpt-texture-set" ${blocked || !tile || texture?.layers?.length ? 'disabled' : ''}>${icon('image')}${texture ? 'Replace PNG…' : 'Set PNG…'}</button>
      ${texture ? `<button type="button" class="icon" data-action="sculpt-texture-download" aria-label="Download texture PNG" title="Download texture PNG" ${blocked ? 'disabled' : ''}>${icon('download')}</button>
      <button type="button" class="icon" data-action="sculpt-texture-remove" aria-label="Remove texture" title="Remove texture" ${blocked ? 'disabled' : ''}>${icon('trash-2')}</button>` : ''}
    </div>
    <p class="muted">${texture?.layers?.length?'Flatten this texture in the editor before replacing its PNG.':'PNG textures appear in Shaded and Color.'}</p>
    <p id="sculpt-texture-note" role="status" class="muted"${sculptTextureNote ? '' : ' hidden'}>${escape(sculptTextureNote)}</p>
  </section>`
}

let textureEditor
const sculptTextureDimensions = {side: 4096, pixels: 16_777_216, slots: 16}

function sculptTextureEditorDialog() {
  return `<dialog id="sculpt-texture-editor" aria-labelledby="sculpt-paint-heading">
    <div class="sculpt-paint-header"><div><h2 id="sculpt-paint-heading">Texture editor</h2>
      <p id="sculpt-paint-slot"></p></div>
      <button type="button" id="sculpt-paint-done" class="cta">Done</button>
    </div>
    <form id="sculpt-texture-create-form" hidden>
      <div class="pair">
        <label>Width <input id="sculpt-create-width" name="width" type="number" value="512" min="1" max="${sculptTextureDimensions.side}" step="1" required></label>
        <label>Height <input id="sculpt-create-height" name="height" type="number" value="512" min="1" max="${sculptTextureDimensions.side}" step="1" required></label>
      </div>
      <label>Background <select id="sculpt-create-background" name="background"><option value="transparent">Transparent</option><option value="color">Solid color</option></select></label>
      <label id="sculpt-create-color-label" hidden>Color <input id="sculpt-create-color" name="color" type="color" value="#808080"></label>
      <button type="submit" id="sculpt-create-submit" class="cta">Create texture</button>
    </form>
    <section id="sculpt-paint-main" aria-label="Paint texture" hidden>
      <div class="sculpt-paint-tools">
        <label class="sculpt-channel-picker">Channel<select id="sculpt-texture-channel">${Object.entries(sculptChannelNames).map(([value,label])=>`<option value="${value}">${label}</option>`).join('')}</select></label>
        <div class="sculpt-paint-brushes" role="group" aria-label="Texture tool">
          <button type="button" id="sculpt-paint-brush" aria-pressed="true">${icon('brush')}Brush</button>
          <button type="button" id="sculpt-paint-eraser" aria-pressed="false">${icon('eraser')}Eraser</button>
        </div>
        <label id="sculpt-paint-color-label" class="sculpt-paint-color-label">Color<input id="sculpt-paint-color" type="color" value="#6547ec"></label>
        <label class="sculpt-paint-wire"><input type="checkbox" id="sculpt-paint-wire" checked> UV wire</label>
        <div class="sculpt-paint-history" role="group" aria-label="Texture edit history">
          <button type="button" id="sculpt-paint-undo" aria-label="Undo texture edit" title="Undo texture edit">${icon('undo-2')}</button>
          <button type="button" id="sculpt-paint-redo" aria-label="Redo texture edit" title="Redo texture edit">${icon('redo-2')}</button>
        </div>
      </div>
      <div class="sculpt-paint-settings">
        <label id="sculpt-channel-value-label" hidden>Channel value (%)<input id="sculpt-channel-value" type="number" min="0" max="100" step="any" value="50"></label>
        <label id="sculpt-mask-value-label" hidden>Mask ink (%)<input id="sculpt-mask-value" type="number" min="0" max="100" step="any" value="100"></label>
        <label>Diameter (px)<input id="sculpt-paint-size" type="number" min="0.5" max="5000" step="any" value="20"></label>
        <label>Opacity (%)<input id="sculpt-paint-opacity" type="number" min="0" max="100" step="any" value="100"></label>
        <label>Hardness (%)<input id="sculpt-paint-hardness" type="number" min="0" max="100" step="any" value="100"></label>
      </div>
      <div class="sculpt-layer-workspace">
      <div id="sculpt-paint-viewport">
        <div id="sculpt-paint-load" hidden><p id="sculpt-paint-load-status" role="status"></p>
          <button id="sculpt-paint-load-retry" type="button" hidden>Retry preview</button></div>
        <div id="sculpt-paint-surface">
          <canvas id="sculpt-paint-canvas" tabindex="0" aria-label="Texture painting surface" aria-describedby="sculpt-paint-help"></canvas>
          <canvas id="sculpt-paint-overlay" aria-hidden="true"></canvas>
          <svg id="sculpt-mask-stroke" aria-hidden="true" hidden><polyline fill="none" stroke-linecap="round" stroke-linejoin="round"></polyline></svg>
          <span id="sculpt-paint-cursor" hidden></span>
        </div>
      </div>
      ${sculptTextureLayersPanel()}
      </div>
      <p class="muted" id="sculpt-paint-help">Drag to paint. With the canvas focused, use arrows to move and Space to stamp.</p>
    </section>
    <p id="sculpt-paint-status" role="status" hidden></p>
  </dialog>`
}

function currentEditorSlot(editor = textureEditor) {
  if (mode !== 'sculpt' || !editor || doc.sculpt?.asset !== editor.mesh) return null
  const index = doc.sculpt.summary.materials.indexOf(editor.material)
  if (!doc.sculpt.material_tiles?.[index]?.includes(editor.tile)) return null
  const texture = sculptTextures().find(item => item.material === editor.material && item.tile === editor.tile)
  return {index, texture}
}

function sculptPaintStatus(message) {
  const status = $('#sculpt-paint-status')
  status.textContent = message
  status.hidden = !message
}

window.addEventListener('beforeunload',event=>{
  if (!textureEditor?.layerDraft) return
  event.preventDefault()
  event.returnValue=''
})

function sculptTextureLayers(texture) {
  if (!texture) return []
  return texture.layers?.length ? texture.layers : [{id:'base',name:'Base',asset:texture.asset,opacity:1,blend:'normal',visible:true}]
}

function sculptSelectedLayer(editor,texture) {
  const layers=sculptTextureLayers(texture)
  return layers.find(layer=>layer.id===editor.layer) ?? layers.at(-1)
}

function sculptLayerSource(editor,texture) {
  const layer=sculptSelectedLayer(editor,texture)
  if (!layer) return undefined
  if (sculptMaskPaintTarget(editor,layer)) return sculptMaskPath(editor,layer)
  const channel=sculptScalarChannel(editor)
  if (channel) return sculptChannelPath(editor,channel,layer)
  return editor.composite?texture.asset:layer.asset
}

const sculptChannelNames={color:'Color',roughness:'Roughness',metallic:'Metallic'}
const sculptScalarChannel=editor=>['roughness','metallic'].includes(editor.channel)?editor.channel:null

function sculptChannelPath(editor,channel,layer,revision=doc.revision) {
  const query=new URLSearchParams({material:editor.material,tile:editor.tile,channel,revision})
  if (!editor.composite) query.set('layer',layer.id)
  return projectPrefix+'/texture-channel.png?'+query
}

function sculptChannelPanel() {
  return `<section id="sculpt-channel-actions" aria-label="Scalar channel" hidden>
    <div class="sculpt-layer-actions">
      <button type="button" id="sculpt-channel-fill">Fill channel</button>
      <button type="button" id="sculpt-channel-remove">Remove channel</button>
      <button type="button" id="sculpt-channel-download">Download PNG</button>
    </div>
    <p id="sculpt-channel-hint" class="muted"></p>
    <p id="sculpt-channel-status" role="status" hidden></p>
  </section>`
}

function syncSculptChannels(editor,layer,blocked) {
  const channel=sculptScalarChannel(editor), mask=sculptMaskPaintTarget(editor,layer)
  const scalar=Boolean(channel && !mask), writable=!blocked && Boolean(layer?.visible) && !editor.composite
  $('#sculpt-texture-channel').value=channel ?? 'color'
  $('#sculpt-texture-channel').disabled=blocked
  $('#sculpt-channel-actions').hidden=!scalar
  $('#sculpt-channel-value-label').hidden=!scalar || Boolean(editor.composite)
  $('#sculpt-channel-value').disabled=blocked
  $('#sculpt-channel-fill').disabled=!writable
  $('#sculpt-channel-remove').disabled=blocked || Boolean(editor.composite) || !layer?.[channel]
  $('#sculpt-channel-download').disabled=blocked || !layer || Boolean(editor.channelDownload)
  $('#sculpt-paint-eraser').disabled ||= scalar && !layer?.[channel]
  const defaultValue=channel==='roughness'?'50%':'0%'
  $('#sculpt-channel-hint').textContent=scalar?
    `${editor.composite?'Saved composite':'Selected layer over the default '+defaultValue}. Exported channel PNG only. Lighting and GLB are unchanged.`:''
  const status=$('#sculpt-channel-status')
  status.textContent=editor.channelStatus ?? ''
  status.hidden=!status.textContent
  $('#sculpt-mask-target').options[0].textContent=channel?sculptChannelNames[channel]:'Layer color'
  if (scalar) $('#sculpt-paint-color-label').hidden=true
}

async function fetchSculptScalar(url,signal,current) {
  const delays=[150,300,600,1200,1800,2400]
  for (let attempt=0;;attempt++) {
    signal.throwIfAborted()
    if (!current()) throw Error('The project or selected texture changed. Try again.')
    const response=await fetch(url,{signal})
    if (response.status!==503 || attempt===delays.length) return response
    await response.body?.cancel()
    await waitForRenderRetry(signal,delays[attempt])
  }
}

function sculptPaintLoadStatus(message='',retry=false) {
  $('#sculpt-paint-load').hidden=!message
  $('#sculpt-paint-load-status').textContent=message
  $('#sculpt-paint-load-retry').hidden=!retry
}

async function downloadSculptChannel(editor,layer,channel) {
  if (editor.channelDownload || editor.working || editor.stroke || editor.layerDraft) return
  const revision=doc.revision, composite=Boolean(editor.composite), controller=new AbortController()
  const valid=()=>textureEditor===editor && !controller.signal.aborted && editor.channelDownload===controller &&
    sculptScalarChannel(editor)===channel && Boolean(editor.composite)===composite &&
    !sculptMaskPaintTarget(editor,sculptSelectedLayer(editor,currentEditorSlot(editor)?.texture)) &&
    (composite || sculptSelectedLayer(editor,currentEditorSlot(editor)?.texture)?.id===layer.id)
  editor.channelDownload=controller
  editor.channelStatus='Preparing channel PNG…'
  syncSculptTextureEditor()
  try {
    const response=await fetchSculptScalar(sculptChannelPath(editor,channel,layer,revision),controller.signal,
      ()=>valid() && doc.revision===revision)
    if (response.status===409) throw Error('The project changed. Download again from the latest channel.')
    if (!response.ok) await jsonReply(response)
    const blob=await response.blob()
    if (!valid()) return
    const current=await readState(stateTag)
    if (!valid()) return
    if (current && current.next.revision>doc.revision) acceptState(current)
    if (doc.revision!==revision || current && current.next.revision!==revision)
      throw Error('The project changed. Download again from the latest channel.')
    if (blob.type.split(';')[0]!=='image/png' || !blob.size) throw Error('Studio did not return a channel PNG.')
    const disposition=response.headers.get('Content-Disposition') ?? ''
    const filename=/filename="([a-z0-9][a-z0-9._-]*[.]png)"/i.exec(disposition)?.[1]
    saveDownload(blob,filename || `${channel}-${editor.tile}.png`)
    editor.channelStatus='Download started.'
  } catch(error) {
    if (!controller.signal.aborted) editor.channelStatus=error.message || 'Could not download the channel.'
  } finally {
    if (textureEditor===editor && editor.channelDownload===controller) {
      if (editor.channelStatus==='Preparing channel PNG…') editor.channelStatus=''
      editor.channelDownload=undefined
      syncSculptTextureEditor()
    }
  }
}

function setupSculptTextureChannels() {
  $('#sculpt-texture-channel').addEventListener('change',event=>{
    const editor=textureEditor
    if (!editor || editor.stroke || editor.working || editor.layerDraft) return
    editor.channel=event.target.value
    editor.maskTarget=false
    editor.channelStatus=''
    editor.channelDownload?.abort()
    syncSculptTextureEditor()
  })
  $('#sculpt-channel-actions').addEventListener('click',event=>{
    const control=event.target.closest('button'), editor=textureEditor
    if (!editor || !control || editor.stroke || editor.working || editor.layerDraft) return
    const layer=sculptSelectedLayer(editor,currentEditorSlot(editor)?.texture), channel=sculptScalarChannel(editor)
    if (!layer || !channel || sculptMaskPaintTarget(editor,layer)) return
    const action=control.id.slice('sculpt-channel-'.length), revision=doc.revision
    if (action==='download') {downloadSculptChannel(editor,layer,channel);return}
    if (editor.composite || !['fill','remove'].includes(action)) return
    if (action==='remove' && (!layer[channel] || !window.confirm(`Remove the selected layer’s ${channel} channel? Undo can restore it.`))) return
    const ink=$('#sculpt-channel-value')
    if (action==='fill' && (!layer.visible || !ink.value || !ink.reportValidity())) return
    const value=action==='fill'?{value:ink.valueAsNumber/100}:{}
    saveSculptPaint(editor,{op:action+'_texture_channel',material:editor.material,tile:editor.tile,layer:layer.id,channel,...value},revision)
  })
}

function sculptMaskPanel() {
  return `<section id="sculpt-mask-controls" aria-label="Texture layer mask">
    <h4 id="sculpt-mask-title">Mask</h4>
    <div class="sculpt-mask-options">
      <label class="sculpt-layer-field">Background<select id="sculpt-mask-background"><option value="white">White · Reveal</option><option value="black">Black · Hide</option></select></label>
      <button type="button" id="sculpt-mask-add">Add mask</button>
    </div>
    <div id="sculpt-mask-existing" hidden>
      <label class="sculpt-mask-enabled"><input type="checkbox" id="sculpt-mask-enabled"> Mask enabled</label>
      <label class="sculpt-layer-field">Paint target<select id="sculpt-mask-target"><option value="color">Layer color</option><option value="mask">Layer mask</option></select></label>
      <div class="sculpt-layer-actions">
        <button type="button" id="sculpt-mask-invert">Invert</button>
        <button type="button" id="sculpt-mask-clear">Clear</button>
        <button type="button" id="sculpt-mask-remove">Remove</button>
        <button type="button" id="sculpt-mask-download" title="Save the evaluated mask as 16-bit grayscale PNG">Download mask</button>
      </div>
    </div>
    <p class="muted" id="sculpt-mask-hint"></p>
    <p id="sculpt-mask-status" role="status" hidden></p>
  </section>`
}

function sculptMaskPath(editor,layer,revision=doc.revision) {
  const query=new URLSearchParams({material:editor.material,tile:editor.tile,layer:layer.id,revision})
  return projectPrefix+'/texture-mask.png?'+query
}

function sculptMaskPaintTarget(editor,layer) {
  return Boolean(editor.maskTarget && !editor.composite && layer?.mask?.enabled)
}

function syncSculptMask(editor,layer,blocked) {
  const mask=layer?.mask, target=sculptMaskPaintTarget(editor,layer)
  const pending=editor.maskPending?.id===layer?.id?editor.maskPending:null
  if (!mask?.enabled) editor.maskTarget=false
  const background=$('#sculpt-mask-background')
  if (mask) background.value=pending?.background ?? mask.background
  else if (editor.maskLayer!==layer?.id) background.value='white'
  editor.maskLayer=layer?.id
  $('#sculpt-mask-existing').hidden=!mask
  $('#sculpt-mask-add').hidden=Boolean(mask)
  $('#sculpt-mask-add').disabled=blocked || !layer
  background.disabled=blocked || !layer
  $('#sculpt-mask-enabled').checked=Boolean(pending?.enabled ?? mask?.enabled)
  $('#sculpt-mask-target').value=editor.maskTarget?'mask':'color'
  for (const action of ['enabled','target','invert','clear','remove','download']) {
    const control=$('#sculpt-mask-'+action)
    control.disabled=blocked || !mask ||
      (['target','download'].includes(action) && !mask.enabled) ||
      (action==='target' && editor.composite) || (action==='download' && Boolean(editor.maskDownload))
  }
  $('#sculpt-mask-value-label').hidden=!target || editor.tool==='erase'
  $('#sculpt-mask-value').disabled=blocked
  $('#sculpt-paint-color-label').hidden=target || editor.tool==='erase'
  $('#sculpt-mask-hint').textContent=!mask?'White reveals the layer. Black hides it.':
    !mask.enabled?'Enable the mask to view, paint or download it.':
      target?'White reveals, black hides. Erasing restores the background.':'Paint color or switch to the mask. Use Composite to view the masked texture.'
  const status=$('#sculpt-mask-status')
  status.textContent=editor.maskStatus ?? ''
  status.hidden=!status.textContent
}

async function downloadSculptMask(editor,layer) {
  if (editor.maskDownload || !layer.mask?.enabled || editor.working || editor.stroke || editor.layerDraft) return
  const revision=doc.revision, controller=new AbortController()
  editor.maskDownload=controller
  editor.maskStatus='Preparing mask PNG…'
  syncSculptTextureEditor()
  try {
    const response=await fetchSculptScalar(sculptMaskPath(editor,layer,revision),controller.signal,
      ()=>textureEditor===editor && editor.maskDownload===controller && doc.revision===revision &&
        sculptSelectedLayer(editor,currentEditorSlot(editor)?.texture)?.id===layer.id)
    if (response.status===409) throw Error('The project changed. Download again from the latest mask.')
    if (!response.ok) await jsonReply(response)
    const blob=await response.blob()
    if (textureEditor!==editor || controller.signal.aborted || editor.maskDownload!==controller) return
    const current=await readState(stateTag)
    if (textureEditor!==editor || controller.signal.aborted || editor.maskDownload!==controller) return
    if (current && current.next.revision>doc.revision) acceptState(current)
    if (doc.revision!==revision || current && current.next.revision!==revision ||
        sculptSelectedLayer(editor,currentEditorSlot(editor)?.texture)?.id!==layer.id)
      throw Error('The project or selected layer changed. Download again after review.')
    if (blob.type.split(';')[0]!=='image/png' || !blob.size) throw Error('Studio did not return a mask PNG.')
    const disposition=response.headers.get('Content-Disposition') ?? ''
    const filename=/filename="([a-z0-9][a-z0-9._-]*[.]png)"/i.exec(disposition)?.[1]
    saveDownload(blob,filename || `mask-${editor.tile}-${layer.id}.png`)
    editor.maskStatus='Download started.'
  } catch(error) {
    if (!controller.signal.aborted) editor.maskStatus=error.message || 'Could not download the mask.'
  } finally {
    if (textureEditor===editor && editor.maskDownload===controller) {
      editor.maskDownload=undefined
      syncSculptTextureEditor()
    }
  }
}

function setupSculptTextureMasks() {
  $('#sculpt-mask-controls').addEventListener('change',event=>{
    const control=event.target, editor=textureEditor
    if (!editor || editor.working || editor.stroke || editor.layerDraft) return
    const layer=sculptSelectedLayer(editor,currentEditorSlot(editor)?.texture)
    if (!layer?.mask) return
    if (control.id==='sculpt-mask-target') {
      editor.maskTarget=control.value==='mask'
      editor.maskStatus=''
      syncSculptTextureEditor()
    } else if (['sculpt-mask-enabled','sculpt-mask-background'].includes(control.id)) {
      const field=control.id==='sculpt-mask-enabled'?{enabled:control.checked}:{background:control.value}
      editor.maskPending={id:layer.id,...field}
      saveSculptPaint(editor,{op:'set_texture_mask',material:editor.material,tile:editor.tile,layer:layer.id,...field},doc.revision)
        .finally(()=>{
          editor.maskPending=undefined
          if (textureEditor===editor) syncSculptTextureEditor()
        })
    }
  })
  $('#sculpt-mask-controls').addEventListener('click',event=>{
    const control=event.target.closest('button'), editor=textureEditor
    if (!control || !editor || editor.working || editor.stroke || editor.layerDraft) return
    const layer=sculptSelectedLayer(editor,currentEditorSlot(editor)?.texture)
    if (!layer) return
    const action=control.id.slice('sculpt-mask-'.length), revision=doc.revision
    if (action==='download') {downloadSculptMask(editor,layer);return}
    if (action==='add' ? Boolean(layer.mask) : !layer.mask || !['invert','clear','remove'].includes(action)) return
    if (['clear','remove'].includes(action) && !window.confirm(action==='clear'?
      'Clear the mask strokes and keep its background? Undo restores the strokes.':
      'Remove this mask and keep the layer color? Undo restores the mask.')) return
    const fields=action==='add'?{background:$('#sculpt-mask-background').value}:{}
    editor.maskStatus=''
    saveSculptPaint(editor,{op:action+'_texture_mask',material:editor.material,tile:editor.tile,layer:layer.id,...fields},
      revision,undefined,()=>{
        if (action==='add') {editor.maskTarget=true;editor.composite=false}
        if (action==='remove') editor.maskTarget=false
      })
  })
}

function clearSculptMaskTrace() {
  const trace=$('#sculpt-mask-stroke')
  trace.setAttribute('hidden','')
  trace.firstElementChild.removeAttribute('points')
}

function showSculptMaskTrace(editor,stroke) {
  const trace=$('#sculpt-mask-stroke'), line=trace.firstElementChild, points=stroke.payload.points
  trace.setAttribute('viewBox',`0 0 ${editor.texture.width} ${editor.texture.height}`)
  line.setAttribute('stroke-width',stroke.payload.size)
  line.setAttribute('points',(points.length===1?[...points,[points[0][0]+.0001,points[0][1]]]:points).map(([x,y])=>`${x},${y}`).join(' '))
  trace.removeAttribute('hidden')
}

function sculptTextureLayersPanel() {
  return `<section id="sculpt-layer-list" aria-label="Texture layers">
    <div class="sculpt-layer-heading"><h3>Layers</h3><label><input type="checkbox" id="sculpt-layer-composite"> Composite</label></div>
    <label class="sculpt-layer-field">Paint layer<select id="sculpt-layer-select"></select></label>
    <form id="sculpt-layer-properties">
      <label class="sculpt-layer-field">Name<input id="sculpt-layer-name" required maxlength="256"></label>
      <div class="sculpt-layer-pair">
        <label class="sculpt-layer-field">Opacity (%)<input type="number" min="0" max="100" step="any" id="sculpt-layer-opacity" required></label>
        <label class="sculpt-layer-field">Blend<select id="sculpt-layer-blend"><option value="normal">Normal</option><option value="multiply">Multiply</option><option value="screen">Screen</option><option value="add">Add</option></select></label>
      </div>
      <label><input type="checkbox" id="sculpt-layer-visible"> Visible in texture</label>
      <div class="sculpt-layer-actions">
        <button type="submit" id="sculpt-layer-save" class="cta" disabled>Save layer</button>
        <button type="button" id="sculpt-layer-discard" hidden>Discard</button>
        <button type="button" id="sculpt-layer-review" hidden>Review latest</button>
      </div>
    </form>
    <p id="sculpt-layer-review-status" class="muted" hidden></p>
    <div class="sculpt-layer-actions">
      <button type="button" id="sculpt-layer-up" aria-label="Move texture layer up">Up</button>
      <button type="button" id="sculpt-layer-down" aria-label="Move texture layer down">Down</button>
      <button type="button" id="sculpt-layer-duplicate">Duplicate</button>
      <button type="button" id="sculpt-layer-remove">Remove</button>
      <button type="button" id="sculpt-layer-flatten">Flatten</button>
    </div>
    <form id="sculpt-layer-add-form" class="sculpt-layer-actions">
      <label class="sculpt-layer-field">New layer<select id="sculpt-layer-background"><option value="transparent">Transparent</option><option value="color">Solid color</option></select></label>
      <label id="sculpt-layer-color-label" class="sculpt-layer-field" hidden>Color<input id="sculpt-layer-color" type="color" value="#ffffff"></label>
      <button type="submit" id="sculpt-layer-add">Add layer</button>
    </form>
    <p id="sculpt-layer-hint" class="muted"></p>
    ${sculptChannelPanel()}
    ${sculptMaskPanel()}
  </section>`
}

function syncSculptLayerControls(editor,texture) {
  if (!texture?.layers?.length && !sculptScalarChannel(editor)) editor.composite=false
  const layers=sculptTextureLayers(texture), layer=sculptSelectedLayer(editor,texture), draft=editor.layerDraft
  const channel=sculptScalarChannel(editor)
  if (editor.tool==='erase' && channel && !layer?.[channel] && !editor.composite && !sculptMaskPaintTarget(editor,layer)) editor.tool='normal'
  const index=layers.indexOf(layer), picker=$('#sculpt-layer-select'), blocked=Boolean(editor.working || editor.stroke || !texture)
  const stale=Boolean(draft && draft.revision!==doc.revision), removed=Boolean(draft && !layers.some(item=>item.id===draft.id))
  const visible=Boolean(layer?.visible), composite=$('#sculpt-layer-composite')
  if (!draft) editor.layer=layer?.id
  const options=[...layers].reverse().map(item=>[item.id,item.name+(item.visible?'':' · Hidden')])
  if (removed) options.unshift([draft.id,'Removed layer'])
  if (JSON.stringify(options)!==editor.layerOptionKey) {
    picker.replaceChildren(...options.map(([id,name])=>new Option(name,id)))
    editor.layerOptionKey=JSON.stringify(options)
  }
  picker.value=draft?.id ?? layer?.id ?? ''
  picker.disabled=blocked || Boolean(draft)
  composite.checked=Boolean(editor.composite)
  composite.disabled=blocked || (!texture?.layers?.length && !sculptScalarChannel(editor))
  const values=draft?.fields ?? {}
  for (const field of ['name','opacity','blend','visible']) {
    const control=$('#sculpt-layer-'+field)
    control.disabled=blocked || removed
    const value=values[field] ?? (field==='opacity'?(layer?.opacity ?? 1)*100:layer?.[field])
    if (field==='visible') control.checked=Boolean(value)
    else if (control!==document.activeElement || !draft) control.value=value ?? ''
  }
  $('#sculpt-layer-save').disabled=blocked || !draft || stale || removed
  $('#sculpt-layer-discard').hidden=!draft
  $('#sculpt-layer-discard').disabled=Boolean(editor.working || editor.stroke)
  $('#sculpt-layer-review').hidden=!stale || removed
  $('#sculpt-layer-review').disabled=blocked
  const review=$('#sculpt-layer-review-status')
  review.textContent=removed?'The layer was removed. Discard its draft to continue.':stale?
    `Saved layer ${layer.name}, ${Math.round(layer.opacity*10000)/100}% opacity, ${layer.blend}, ${layer.visible?'visible':'hidden'}. Review before saving.`:''
  review.hidden=!review.textContent
  const structural=blocked || Boolean(draft)
  const disabled={up:index<0 || index>=layers.length-1,down:index<=0,duplicate:!layer || layers.length>=16,remove:layers.length<=1,
    flatten:!texture?.layers?.length,add:layers.length>=16}
  for (const [control,invalid] of Object.entries(disabled)) $('#sculpt-layer-'+control).disabled=structural || invalid
  $('#sculpt-layer-background').disabled=structural
  $('#sculpt-layer-color').disabled=structural
  $('#sculpt-layer-color-label').hidden=$('#sculpt-layer-background').value!=='color'
  $('#sculpt-layer-hint').textContent=editor.composite?'Composite preview. Turn it off to paint a layer.':!visible?
    'Show this layer before painting.':'Paint edits the selected layer. Use Composite to see the saved result.'
  for (const tool of ['brush','eraser']) $('#sculpt-paint-'+tool).disabled=blocked || editor.composite || !visible || Boolean(draft)
  if (editor.composite || !visible || draft) $('#sculpt-paint-cursor').hidden=true
  syncSculptMask(editor,layer,blocked || Boolean(draft))
  syncSculptChannels(editor,layer,blocked || Boolean(draft))
}

function nextSculptLayerId(layers) {
  const ids=new Set(layers.map(layer=>layer.id))
  let n=1
  while (ids.has('layer-'+n)) n++
  return 'layer-'+n
}

function setupSculptLayerControls() {
  const panel=$('#sculpt-layer-list'), properties=$('#sculpt-layer-properties')
  panel.addEventListener('input',event=>{
    const editor=textureEditor, control=event.target
    if (!editor || editor.working || editor.stroke || !control.id.startsWith('sculpt-layer-')) return
    const texture=currentEditorSlot(editor)?.texture, field=control.id.slice('sculpt-layer-'.length)
    const layer=sculptSelectedLayer(editor,texture)
    if (!layer) return
    if (field==='select') {
      if (!editor.layerDraft) {editor.layer=control.value;editor.composite=false;editor.maskTarget=false;editor.maskStatus=''}
    } else if (field==='composite') editor.composite=control.checked
    else if (['name','opacity','blend','visible'].includes(field)) {
      const value=field==='visible'?control.checked:control.value
      editor.layerDraft ??={id:layer.id,revision:doc.revision,fields:{}}
      editor.layerDraft.fields[field]=value
    } else if (field!=='background') return
    syncSculptTextureEditor()
  })
  panel.addEventListener('click',event=>{
    const button=event.target.closest('button'), editor=textureEditor
    if (!button || !editor || editor.working || editor.stroke) return
    const action=button.id.slice('sculpt-layer-'.length), texture=currentEditorSlot(editor)?.texture
    if (action==='discard' || action==='review') {
      if (action==='discard') editor.layerDraft=undefined
      else if (editor.layerDraft) editor.layerDraft.revision=doc.revision
      syncSculptTextureEditor()
      return
    }
    if (editor.layerDraft || !['up','down','duplicate','remove','flatten'].includes(action)) return
    const layers=sculptTextureLayers(texture), layer=sculptSelectedLayer(editor,texture), index=layers.indexOf(layer)
    if (!layer) return
    const target={material:editor.material,tile:editor.tile}, layerTarget={...target,layer:layer.id}
    let change, selected=layer.id
    if (action==='up' || action==='down') change={op:'set_texture_layer',...layerTarget,index:index+(action==='up'?1:-1)}
    else if (action==='duplicate') {
      selected=nextSculptLayerId(layers)
      change={op:'duplicate_texture_layer',...layerTarget,new_layer:selected}
    } else if (action==='remove') {
      if (!window.confirm('Remove this texture layer? Undo can restore it.')) return
      change={op:'remove_texture_layer',...layerTarget}
      selected=(layers[index+1] ?? layers[index-1])?.id
    } else {
      if (!window.confirm('Flatten all layers into the saved composite? Undo restores the layers.')) return
      change={op:'flatten_texture',...target}
      selected='base'
    }
    saveSculptPaint(editor,change,doc.revision,undefined,()=>{editor.layer=selected;editor.composite=false})
  })
  properties.addEventListener('submit',event=>{
    event.preventDefault()
    const editor=textureEditor, draft=editor?.layerDraft
    if (!draft || draft.revision!==doc.revision || !properties.reportValidity()) return
    const fields={...draft.fields}
    if (fields.opacity!==undefined) fields.opacity=Number(fields.opacity)/100
    if (fields.name!==undefined && (!fields.name.trim() || Array.from(fields.name).length>128 || /[\x00-\x1f\x7f]/.test(fields.name))) {
      sculptPaintStatus('Enter a layer name from 1 to 128 characters without controls.')
      return
    }
    saveSculptPaint(editor,{op:'set_texture_layer',material:editor.material,tile:editor.tile,layer:draft.id,...fields},
      draft.revision,undefined,()=>{editor.layerDraft=undefined})
  })
  $('#sculpt-layer-add-form').addEventListener('submit',event=>{
    event.preventDefault()
    const editor=textureEditor, texture=currentEditorSlot(editor)?.texture
    if (!editor || !texture || editor.layerDraft || editor.stroke) return
    const layers=sculptTextureLayers(texture)
    if (layers.length>=16) return
    const id=nextSculptLayerId(layers), background=$('#sculpt-layer-background').value==='color'?$('#sculpt-layer-color').value:'transparent'
    saveSculptPaint(editor,{op:'add_texture_layer',material:editor.material,tile:editor.tile,layer:id,name:'Layer '+id.slice(6),background},
      doc.revision,undefined,()=>{editor.layer=id;editor.composite=false})
  })
}

function openSculptTextureEditor(create) {
  if (busy || importing || sculptTextureBusy || textureEditor) return
  const {material, tile, texture} = sculptTextureSlot()
  if (material == null || !Number.isInteger(tile) || create === Boolean(texture)) return
  textureEditor = {mesh: doc.sculpt.asset, material, tile, create, revision: doc.revision, tool: 'normal', undo: 0, redo: 0}
  const dialog = $('#sculpt-texture-editor')
  $('#sculpt-texture-create-form').reset()
  $('#sculpt-create-color-label').hidden = true
  sculptPaintStatus('')
  $('#sculpt-layer-add-form').reset()
  dialog.showModal()
  syncSculptTextureEditor()
  $(create ? '#sculpt-create-width' : '#sculpt-paint-brush').focus()
}

function syncSculptTextureEditor() {
  const editor = textureEditor
  if (!editor) return
  const slot = currentEditorSlot(editor), {texture} = slot || {}
  $('#sculpt-paint-heading').textContent = editor.create ? 'Create texture' : 'Paint texture'
  $('#sculpt-paint-slot').textContent = `${editor.material} · Tile ${editor.tile}${texture ? ` · ${texture.width} × ${texture.height} px` : ''}`
  $('#sculpt-texture-create-form').hidden = !editor.create
  $('#sculpt-paint-main').hidden = editor.create
  const blocked = editor.working || Boolean(editor.stroke) || !slot
  $('#sculpt-paint-done').disabled = Boolean(editor.working || editor.layerDraft)
  syncSculptLayerControls(editor,texture)
  $('#sculpt-create-submit').disabled = blocked || Boolean(texture) || editor.revision !== doc.revision
  $('#sculpt-paint-undo').disabled = blocked || editor.layerDraft || !editor.undo || editor.revision !== doc.revision
  $('#sculpt-paint-redo').disabled = blocked || editor.layerDraft || !editor.redo || editor.revision !== doc.revision
  $('#sculpt-paint-brush').setAttribute('aria-pressed', String(editor.tool === 'normal'))
  $('#sculpt-paint-eraser').setAttribute('aria-pressed', String(editor.tool === 'erase'))
  if (!slot) {
    if (editor.stroke) finishSculptPaint(false)
    clearSculptPaintImage(editor)
    sculptPaintStatus('The mesh or tile changed. Close the editor and choose a texture again.')
    return
  }
  if (editor.create) {
    if (texture || !editor.working && editor.revision !== doc.revision)
      sculptPaintStatus('The project changed. Close and reopen Create texture to review this slot.')
    return
  }
  if (!texture) {
    if (editor.stroke) finishSculptPaint(false)
    clearSculptPaintImage(editor)
    sculptPaintStatus('This texture was removed. Close the editor to choose another slot.')
    return
  }
  if (!editor.working && editor.revision !== doc.revision) {
    if (editor.stroke) finishSculptPaint(false)
    editor.undo = editor.redo = 0
    editor.revision = doc.revision
    sculptPaintStatus('The project changed. The editor is using the latest saved texture.')
  }
  if (editor.working) return
  const source=sculptLayerSource(editor,texture)
  if (editor.asset !== source) loadSculptPaintImage(editor, texture, source)
  fitSculptPaint()
  drawSculptPaintWire()
}

function clearSculptPaintImage(editor) {
  editor.load?.abort()
  editor.asset = editor.loadedAsset = editor.savedCanvas = null
  sculptPaintLoadStatus()
  const canvas = $('#sculpt-paint-canvas')
  canvas.getContext('2d').clearRect(0, 0, canvas.width, canvas.height)
  $('#sculpt-paint-surface').hidden = true
}

async function loadSculptPaintImage(editor, texture, source) {
  editor.load?.abort()
  const scalar=Boolean(sculptScalarChannel(editor) || sculptMaskPaintTarget(editor,sculptSelectedLayer(editor,texture)))
  const asset=scalar?source:pngAssetPath(source), controller=new AbortController()
  const current=()=>textureEditor===editor && editor.load===controller && !controller.signal.aborted &&
    sculptLayerSource(editor,currentEditorSlot(editor)?.texture)===source
  if (!asset) {clearSculptPaintImage(editor);return}
  editor.asset = source
  editor.loadedAsset=null
  $('#sculpt-paint-surface').hidden=true
  editor.texture = texture
  editor.load = controller
  sculptPaintLoadStatus('Loading texture preview…')
  try {
    const response=scalar?await fetchSculptScalar(asset,controller.signal,current):await fetch(asset,{signal:controller.signal})
    if (!response.ok) {
      if (response.status===503) throw Error('The texture renderer is busy. Retry the preview.')
      if (response.status===409) throw Error('The texture changed. Retry to load the latest preview.')
      const data=await response.json().catch(()=>null)
      throw Error(data?.error || 'Could not load the saved texture.')
    }
    const bitmap = await createImageBitmap(await response.blob())
    try {
      if (!current()) return
      const canvas = $('#sculpt-paint-canvas'), ratio = Math.min(1, 768 / Math.max(texture.width, texture.height))
      canvas.width = Math.max(1, Math.round(texture.width * ratio))
      canvas.height = Math.max(1, Math.round(texture.height * ratio))
      const saved = document.createElement('canvas')
      saved.width = canvas.width
      saved.height = canvas.height
      saved.getContext('2d').drawImage(bitmap, 0, 0, saved.width, saved.height)
      editor.savedCanvas = saved
      editor.loadedAsset = source
      editor.wireKey = null
      editor.point = null
      $('#sculpt-paint-cursor').hidden = true
      sculptPaintLoadStatus()
      $('#sculpt-paint-surface').hidden = false
      paintSculptSurface(editor)
      fitSculptPaint()
      drawSculptPaintWire()
    } finally { bitmap.close() }
  } catch (error) {
    if (current()) sculptPaintLoadStatus(error.message || 'Could not load the saved texture.',true)
  } finally {
    if (editor.load===controller) editor.load=undefined
  }
}

function fitSculptPaint() {
  if (!textureEditor?.savedCanvas) return
  const viewport = $('#sculpt-paint-viewport'), surface = $('#sculpt-paint-surface')
  const {width, height} = textureEditor.texture
  const style = getComputedStyle(viewport)
  const availableWidth = viewport.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight)
  const availableHeight = viewport.clientHeight - parseFloat(style.paddingTop) - parseFloat(style.paddingBottom)
  const scale = Math.min(availableWidth / width, availableHeight / height)
  surface.style.width = `${Math.max(1, width * scale)}px`
  surface.style.height = `${Math.max(1, height * scale)}px`
}

function drawSculptPaintWire() {
  const editor = textureEditor, canvas = $('#sculpt-paint-overlay')
  const enabled = $('#sculpt-paint-wire').checked, slot = currentEditorSlot(editor)
  const geometry = sculptGeometry?.key === meshKey(doc.sculpt) ? sculptGeometry.data : null
  canvas.hidden = !enabled || !editor?.savedCanvas || !slot || !geometry
  if (canvas.hidden) return
  const source = $('#sculpt-paint-canvas')
  if (editor.wireKey?.geometry === geometry && editor.wireKey.width === source.width && editor.wireKey.height === source.height) return
  editor.wireKey = {geometry, width: source.width, height: source.height}
  canvas.width = source.width
  canvas.height = source.height
  const context = canvas.getContext('2d'), outline = new Path2D()
  const u = (editor.tile - 1001) % 10, v = Math.floor((editor.tile - 1001) / 10)
  const {uvs, triangles, material_indices: materials} = geometry
  let count = 0
  for (const [i, triangle] of triangles.entries()) {
    if ((materials[i] ?? 0) !== slot.index) continue
    const [a, b, c] = triangle.map(id => uvs[id])
    if (!a || !b || !c || [0, 1].some(axis => {
      const min = axis ? v : u
      return Math.max(a[axis], b[axis], c[axis]) < min || Math.min(a[axis], b[axis], c[axis]) > min + 1
    })) continue
    const coord = point => [(point[0] - u) * canvas.width, (v + 1 - point[1]) * canvas.height]
    outline.moveTo(...coord(a))
    outline.lineTo(...coord(b))
    outline.lineTo(...coord(c))
    outline.closePath()
    if (++count >= 65_536) break
  }
  const weight = Math.max(.5, Math.max(canvas.width, canvas.height) / 700)
  context.strokeStyle = '#171529bb'
  context.lineWidth = 2.5 * weight
  context.stroke(outline)
  context.strokeStyle = '#8de9fdcc'
  context.lineWidth = weight
  context.stroke(outline)
}

function sculptPaintSettings(editor) {
  const fields = ['size', 'opacity', 'hardness'].map(name => $('#sculpt-paint-' + name))
  if (fields.some(field => !field.value || !field.checkValidity())) {
    fields.find(field => !field.value || !field.checkValidity())?.reportValidity()
    return null
  }
  const [size, opacity, hardness] = fields.map(field => field.valueAsNumber)
  return {op:'paint_texture', material: editor.material, tile: editor.tile, size, opacity: opacity / 100,
    hardness: hardness / 100, spacing: .1, flow: 1, color: $('#sculpt-paint-color').value, mode: editor.tool, points: []}
}

function paintSculptSurface(editor) {
  if (!editor?.savedCanvas) return
  const output = $('#sculpt-paint-canvas').getContext('2d')
  output.globalCompositeOperation = 'copy'
  output.drawImage(editor.savedCanvas, 0, 0)
  output.globalCompositeOperation = 'source-over'
}

const sculptPaintLinear = Float64Array.from({length: 256}, (_, byte) => {
  const value = byte / 255
  return value <= .04045 ? value / 12.92 : ((value + .055) / 1.055) ** 2.4
})

function sculptPaintSrgb(value) {
  return Math.round(255 * (value <= .0031308 ? 12.92 * value : 1.055 * value ** (1 / 2.4) - .055))
}

function sculptPreviewDab(stroke, x, y) {
  const {coverage, preview, radius, core} = stroke
  const {dx, dy} = stroke
  const left = Math.max(0, Math.floor((x - radius) / dx))
  const right = Math.min(preview.width, Math.ceil((x + radius) / dx))
  const top = Math.max(0, Math.floor((y - radius) / dy))
  const bottom = Math.min(preview.height, Math.ceil((y + radius) / dy))
  if (right <= left || bottom <= top) return 0
  const radius2 = radius * radius, core2 = core * core
  for (let row = top; row < bottom; row++) {
    const y2 = ((row + .5) * dy - y) ** 2
    for (let col = left; col < right; col++) {
      const index = row * preview.width + col
      if (coverage[index] >= 1) continue
      const distance2 = ((col + .5) * dx - x) ** 2 + y2
      if (distance2 >= radius2) continue
      if (distance2 <= core2) coverage[index] = 1
      else {
        const t = (Math.sqrt(distance2) - core) / (radius - core)
        const strength = 1 - t * t * (3 - 2 * t)
        coverage[index] += (1 - coverage[index]) * strength
      }
    }
  }
  stroke.dirty = stroke.dirty
    ? [Math.min(stroke.dirty[0], left), Math.min(stroke.dirty[1], top),
      Math.max(stroke.dirty[2], right), Math.max(stroke.dirty[3], bottom)]
    : [left, top, right, bottom]
  return (right - left) * (bottom - top)
}

function compositeSculptPaintPreview(stroke) {
  const {preview, base, coverage, color, linearColor, payload, dirty} = stroke
  const [left, top, right, bottom] = dirty
  const pixels = preview.data, saved = base.data
  for (let y = top; y < bottom; y++) {
    for (let x = left; x < right; x++) {
      const i = y * preview.width + x, at = i * 4
      const deposit = coverage[i] * payload.opacity
      if (deposit === 0) continue
      const underneath = saved[at + 3] / 255 * (1 - deposit)
      if (payload.mode === 'erase') {
        pixels[at + 3] = Math.round(underneath * 255)
        continue
      }
      const alpha = underneath + deposit
      pixels[at + 3] = Math.round(alpha * 255)
      if (pixels[at + 3] === 0) continue
      for (let channel = 0; channel < 3; channel++) {
        const original = saved[at + channel]
        pixels[at + channel] = underneath === 0 || original === color[channel] ? color[channel]
          : sculptPaintSrgb((sculptPaintLinear[original] * underneath + linearColor[channel] * deposit) / alpha)
      }
    }
  }
  $('#sculpt-paint-canvas').getContext('2d').putImageData(preview, 0, 0, left, top, right - left, bottom - top)
  stroke.dirty = null
}

function showSculptPaintCursor(editor) {
  const cursor = $('#sculpt-paint-cursor')
  const {point, texture} = editor
  cursor.hidden = !point || !texture || editor.composite || Boolean(editor.layerDraft) || !sculptSelectedLayer(editor,currentEditorSlot(editor)?.texture)?.visible
  if (cursor.hidden) return
  const size = Number($('#sculpt-paint-size').value)
  Object.assign(cursor.style, {left: `${100 * point[0] / texture.width}%`, top: `${100 * point[1] / texture.height}%`,
    width: `max(5px, ${100 * size / texture.width}%)`, height: `max(5px, ${100 * size / texture.height}%)`})
}

function sculptPaintPoint(editor, event) {
  const box = $('#sculpt-paint-canvas').getBoundingClientRect(), {width, height} = editor.texture
  return [
    Math.min(width, Math.max(0, (event.clientX - box.left) * width / box.width)),
    Math.min(height, Math.max(0, (event.clientY - box.top) * height / box.height)),
  ]
}

function appendSculptPaint(editor, point) {
  const stroke = editor.stroke, points = stroke.payload.points, last = points.at(-1)
  if (last && last[0] === point[0] && last[1] === point[1]) return
  if (points.length >= photoBrushMaxPoints) {
    finishSculptPaint(false)
    sculptPaintStatus('This stroke is too long. Paint a shorter stroke.')
    return
  }
  points.push(point)
  if (!stroke.raf) stroke.raf = requestAnimationFrame(() => previewSculptPaint(editor, stroke))
}

function previewSculptPaint(editor, stroke) {
  stroke.raf = 0
  if (editor.stroke !== stroke) return
  if (stroke.payload.op!=='paint_texture') {showSculptMaskTrace(editor,stroke);return}
  const points = stroke.payload.points, round = Math.fround
  const step = Math.max(.25, round(round(2 * round(stroke.radius)) * round(stroke.payload.spacing)))
  let dabs = 0, work = 0
  const dab = (x, y) => {
    work += sculptPreviewDab(stroke, x, y)
    dabs++
  }
  if (!stroke.index && points.length) {
    dab(...points[0]); stroke.index = 1; stroke.remaining = step
  }
  while (stroke.index < points.length && dabs < 128 && work < 300_000 && stroke.work + work < 15_000_000) {
    const [ax, ay] = points[stroke.index - 1], [bx, by] = points[stroke.index]
    const length = Math.hypot(bx - ax, by - ay)
    if (stroke.remaining < length - Math.max(1e-12, length * 1e-12)) {
      const t = stroke.remaining / length
      dab(ax + (bx - ax) * t, ay + (by - ay) * t)
      stroke.remaining = round(round(stroke.remaining) + step)
    } else {
      stroke.remaining = round(Math.max(0, stroke.remaining - length))
      stroke.index++
    }
  }
  stroke.work += work
  if (stroke.dirty) compositeSculptPaintPreview(stroke)
  if (stroke.index < points.length && stroke.work < 15_000_000)
    stroke.raf = requestAnimationFrame(() => previewSculptPaint(editor, stroke))
}

function beginSculptPaint(editor, point, pointer) {
  if (!editor?.savedCanvas || busy || editor.working || editor.stroke || editor.revision !== doc.revision ||
    sculptLayerSource(editor,currentEditorSlot(editor)?.texture) !== editor.loadedAsset || editor.composite || editor.layerDraft) return false
  const texture=currentEditorSlot(editor)?.texture, layer=sculptSelectedLayer(editor,texture)
  if (!layer?.visible) {sculptPaintStatus('Show the selected layer before painting.');return false}
  const payload = sculptPaintSettings(editor)
  if (!payload) return false
  if (texture.layers?.length) payload.layer=layer.id
  const mask=sculptMaskPaintTarget(editor,layer), channel=sculptScalarChannel(editor)
  if (mask || channel) {
    const erase=editor.tool==='erase', field=$(mask?'#sculpt-mask-value':'#sculpt-channel-value')
    if (!mask && erase && !layer[channel]) {sculptPaintStatus('Add paint to this channel before erasing.');return false}
    if (!erase && (!field.value || !field.checkValidity())) {field.reportValidity();return false}
    const {color,...brush}=payload
    const operation=mask?{op:'paint_texture_mask'}:{op:'paint_texture_channel',channel}
    const value=erase?{}:{value:field.valueAsNumber/100}
    editor.stroke={pointer,revision:doc.revision,payload:{...brush,...operation,layer:layer.id,...value}}
    appendSculptPaint(editor,point)
    return true
  }
  const {savedCanvas} = editor, {width, height} = savedCanvas, context = savedCanvas.getContext('2d')
  const base = context.getImageData(0, 0, width, height), preview = context.createImageData(width, height)
  preview.data.set(base.data)
  const color = payload.color.slice(1).match(/../g).map(pair => parseInt(pair, 16)), radius = payload.size / 2
  editor.stroke = {pointer, revision: doc.revision, payload, base, preview, color, radius,
    core: radius * Math.min(.999, payload.hardness), dx: editor.texture.width / width, dy: editor.texture.height / height,
    linearColor: color.map(value => sculptPaintLinear[value]), coverage: new Float32Array(width * height), work: 0, index: 0}
  appendSculptPaint(editor, point)
  return true
}

function finishSculptPaint(commit) {
  const editor = textureEditor, stroke = editor?.stroke
  if (!stroke) return
  editor.stroke = null
  clearSculptMaskTrace()
  cancelAnimationFrame(stroke.raf)
  const canvas = $('#sculpt-paint-canvas')
  if (stroke.pointer != null && canvas.hasPointerCapture(stroke.pointer)) canvas.releasePointerCapture(stroke.pointer)
  if (commit && stroke.revision === doc.revision && sculptLayerSource(editor,currentEditorSlot(editor)?.texture) === editor.asset) {
    saveSculptPaint(editor, stroke.payload, stroke.revision)
  } else {
    paintSculptSurface(editor)
    if (commit) sculptPaintStatus('The texture changed. This stroke was discarded.')
  }
}

async function saveSculptPaint(editor, change, revision, history, onSave) {
  if (editor.working || busy || revision !== doc.revision || !currentEditorSlot(editor)) return
  editor.working = true
  sculptPaintStatus('Saving…')
  syncSculptTextureEditor()
  let error = ''
  const report = message => { error = message }
  const saved = history ? await edit(history, null, revision, report) : await apply([change], revision, report)
  if (textureEditor !== editor) return
  const changed = revision !== doc.revision
  if (saved && doc.revision === revision + 1) {
    if (history === 'undo') { editor.undo--; editor.redo++ }
    else if (history === 'redo') { editor.redo--; editor.undo++ }
    else if (editor.create) {
      editor.create = false
      editor.undo = editor.redo = 0
    } else { editor.undo++; editor.redo = 0 }
  } else if (changed) {
    editor.undo = editor.redo = 0
    if (saved && editor.create && currentEditorSlot(editor)?.texture) editor.create = false
  }
  if (saved) onSave?.()
  editor.working = false
  editor.revision = doc.revision
  syncSculptTextureEditor()
  if (editor.loadedAsset === sculptLayerSource(editor,currentEditorSlot(editor)?.texture)) paintSculptSurface(editor)
  if (!saved) {
    sculptPaintStatus(/^revision conflict/i.test(error) ? 'Revision conflict. The project changed before this edit could be saved.' :
      error || 'The texture could not be saved.')
  } else if (doc.revision > revision + 1) {
    sculptPaintStatus('More changes were saved. The editor is using the latest texture.')
  } else sculptPaintStatus(history === 'undo' ? 'Texture edit undone.' : history === 'redo' ? 'Texture edit redone.' : changed ? 'Texture saved.' : 'No pixels changed.')
  if (change?.op === 'create_texture' && saved) $('#sculpt-paint-brush').focus()
}

function setupSculptTextureEditor() {
  const dialog = $('#sculpt-texture-editor'), canvas = $('#sculpt-paint-canvas')
  setupSculptLayerControls()
  setupSculptTextureMasks()
  setupSculptTextureChannels()
  $('#sculpt-paint-load-retry').addEventListener('click',async()=>{
    const editor=textureEditor
    if (!editor || editor.working || editor.stroke || editor.load) return
    const failedSource=editor.asset
    sculptPaintLoadStatus('Checking the saved texture…')
    try {
      const latest=await readState(stateTag)
      if (textureEditor!==editor || editor.working || editor.stroke) return
      if (latest && latest.next.revision>doc.revision) acceptState(latest)
      const texture=currentEditorSlot(editor)?.texture
      if (texture && editor.asset===failedSource && !editor.load && !editor.loadedAsset)
        loadSculptPaintImage(editor,texture,sculptLayerSource(editor,texture))
    } catch(error) {
      if (textureEditor===editor && !editor.load) sculptPaintLoadStatus(error.message || 'Could not check the texture.',true)
    }
  })
  $('#sculpt-paint-done').addEventListener('click', () => dialog.close())
  dialog.addEventListener('cancel', event => {
    if (textureEditor?.working || textureEditor?.stroke || textureEditor?.layerDraft) {
      event.preventDefault()
      finishSculptPaint(false)
      if (textureEditor?.layerDraft) sculptPaintStatus('Save or discard layer changes before closing.')
    }
  })
  dialog.addEventListener('close', () => {
    const editor = textureEditor
    if (!editor) return
    finishSculptPaint(false)
    clearSculptPaintImage(editor)
    editor.maskDownload?.abort()
    editor.channelDownload?.abort()
    textureEditor = null
    const opener = $('#sculpt-texture-paint') || $('#sculpt-texture-create')
    if (opener?.getClientRects().length) opener.focus({preventScroll:true})
    else $('[popovertarget="project-menu"]')?.focus({preventScroll:true})
  })
  $('#sculpt-create-background').addEventListener('change', event => {
    $('#sculpt-create-color-label').hidden = event.target.value !== 'color'
  })
  $('#sculpt-texture-create-form').addEventListener('submit', event => {
    event.preventDefault()
    const editor = textureEditor, slot = currentEditorSlot(editor)
    if (!editor?.create || !slot || slot.texture || editor.revision !== doc.revision) return
    const {width, height, background, color} = event.target.elements
    const total = sculptTextures().reduce((sum, texture) => sum + texture.width * texture.height, width.valueAsNumber * height.valueAsNumber)
    if (sculptTextures().length >= sculptTextureDimensions.slots || total > sculptTextureDimensions.pixels) {
      sculptPaintStatus('This exceeds the project texture budget. Choose smaller dimensions or remove an unused texture.')
      return
    }
    saveSculptPaint(editor, {op: 'create_texture', material: editor.material, tile: editor.tile,
      width: width.valueAsNumber, height: height.valueAsNumber,
      background: background.value === 'color' ? color.value : 'transparent'}, editor.revision)
  })
  for (const [id, tool] of [['brush','normal'],['eraser','erase']])
    $('#sculpt-paint-' + id).addEventListener('click', () => {
      textureEditor.tool = tool
      syncSculptTextureEditor()
    })
  for (const action of ['undo','redo']) $('#sculpt-paint-' + action).addEventListener('click', () => {
    const editor = textureEditor
    if (editor?.[action] && !editor.stroke && !editor.layerDraft) saveSculptPaint(editor, null, editor.revision, action)
  })
  $('#sculpt-paint-wire').addEventListener('change', drawSculptPaintWire)
  $('#sculpt-paint-size').addEventListener('input', () => showSculptPaintCursor(textureEditor))
  new ResizeObserver(fitSculptPaint).observe($('#sculpt-paint-viewport'))
  canvas.addEventListener('pointerdown', event => {
    const editor = textureEditor
    if (!event.isPrimary || event.button !== 0 || !editor?.savedCanvas) return
    if (beginSculptPaint(editor, sculptPaintPoint(editor, event), event.pointerId)) {
      canvas.setPointerCapture(event.pointerId)
      canvas.focus()
      event.preventDefault()
    }
  })
  canvas.addEventListener('pointermove', event => {
    const editor = textureEditor
    if (!editor?.savedCanvas) return
    editor.point = sculptPaintPoint(editor, event)
    showSculptPaintCursor(editor)
    if (editor.stroke?.pointer === event.pointerId) appendSculptPaint(editor, editor.point)
  })
  canvas.addEventListener('pointerleave', () => {
    if (!textureEditor?.stroke && textureEditor) { textureEditor.point = null; showSculptPaintCursor(textureEditor) }
  })
  canvas.addEventListener('pointerup', event => {
    const editor = textureEditor
    if (editor?.stroke?.pointer !== event.pointerId) return
    appendSculptPaint(editor, sculptPaintPoint(editor, event))
    finishSculptPaint(true)
  })
  for (const type of ['pointercancel', 'lostpointercapture']) canvas.addEventListener(type, event => {
    if (textureEditor?.stroke?.pointer === event.pointerId) finishSculptPaint(false)
  })
  dialog.addEventListener('keydown', event => {
    event.stopPropagation()
    const editor = textureEditor
    if (event.key === 'Escape' && editor?.stroke) {
      event.preventDefault()
      finishSculptPaint(false)
    } else if ((event.ctrlKey || event.metaKey) && ['z', 'y'].includes(event.key.toLowerCase()) &&
      !event.target.matches('input,textarea')) {
      event.preventDefault()
      const redo = event.shiftKey || event.key.toLowerCase() === 'y'
      $(redo ? '#sculpt-paint-redo' : '#sculpt-paint-undo').click()
    } else if (event.target === canvas && editor?.savedCanvas) {
      const arrows = {ArrowLeft:[-1,0], ArrowRight:[1,0], ArrowUp:[0,-1], ArrowDown:[0,1]}
      const direction = arrows[event.key], {width, height} = editor.texture
      if (!direction && event.key !== ' ') return
      event.preventDefault()
      editor.point ??= [width / 2, height / 2]
      if (direction) {
        const step = event.shiftKey ? 10 : 1
        editor.point = direction.map((delta, axis) => Math.max(.5, Math.min((axis ? height : width) - .5, editor.point[axis] + delta * step)))
        showSculptPaintCursor(editor)
      } else if (beginSculptPaint(editor, editor.point)) finishSculptPaint(true)
    }
  })
}

function sculptTextureChange(field) {
  if (field.id === 'sculpt-texture-material') {
    sculptMaterial = Number(field.value)
    sculptTile = undefined
  } else if (field.id === 'sculpt-texture-tile') sculptTile = Number(field.value)
  else return false
  sculptTextureNote = ''
  panels()
  return true
}

function chooseSculptTexture() {
  if (busy || importing || sculptTextureBusy) return
  const {material, tile} = sculptTextureSlot()
  if (!Number.isInteger(tile) || material == null) return
  sculptTexturePlacement = {material, tile, revision: doc.revision, asset: doc.sculpt.asset}
  $('#sculpt-texture-file').click()
}

async function uploadSculptTexture(event) {
  const input = event.currentTarget, file = input.files[0], placement = sculptTexturePlacement
  input.value = ''
  sculptTexturePlacement = null
  if (!file || !placement || busy || importing || sculptTextureBusy || mode !== 'sculpt') return
  if (placement.revision !== doc.revision || placement.asset !== doc.sculpt?.asset) {
    setSculptError('The project changed while choosing the texture. Review the slot and choose the PNG again.')
    return
  }
  if (!file.size || file.size > PNG_IMPORT_MAX_BYTES) { setSculptError('Choose a nonempty PNG of at most 16 MiB.'); return }
  const {material, tile, revision} = placement
  sculptTextureBusy = busy = true
  sculptError = ''
  sculptTextureNote = 'Saving texture…'
  panels()
  connection('Saving…')
  try {
    await request(projectPrefix + '/set-texture?' + new URLSearchParams({revision, material, tile}), {
      method: 'POST', headers: {'Content-Type': 'image/png'}, body: file,
    })
    sculptTextureNote = 'Texture saved'
  } catch (error) {
    sculptTextureNote = ''
    setSculptError(error.message)
  }
  try {
    await reloadState()
    connection('Saved locally')
  } catch (error) {
    connection('Disconnected', true)
    setSculptError(error.message)
  } finally {
    busy = sculptTextureBusy = false
    if (mode === 'sculpt') panels()
  }
}

async function removeSculptTexture() {
  if (busy || sculptTextureBusy) return
  const {material, tile, texture} = sculptTextureSlot()
  if (!texture) return
  sculptTextureNote = ''
  sculptError = ''
  if (await apply([{op: 'remove_texture', material, tile}], doc.revision, setSculptError)) {
    sculptTextureNote = 'Texture removed'
    if (mode === 'sculpt') {
      panels()
      $('[data-action="sculpt-texture-set"]')?.focus()
    }
  }
}

async function downloadSculptTexture() {
  if (busy || sculptTextureBusy) return
  const {material, tile, texture} = sculptTextureSlot()
  const url = pngAssetPath(texture?.asset)
  if (!url) return
  try {
    const response = await fetch(url)
    if (!response.ok) await jsonReply(response)
    const image = await response.blob()
    if (mode !== 'sculpt') return
    const slug = material.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') || 'material'
    saveDownload(image, `${project.filename.replace(/\.svg$/i, '')}-${slug}-${tile}.png`)
  } catch (error) {
    setSculptError(error.message)
  }
}

function sculptPanels(left, right, focused) {
  const input = focused?.closest('#sculpt-transform') && focused.name
  const selector = focused?.closest('.sculpt-texture-inspector') && focused.id
  left.innerHTML = `<div class="panelhead"><h3>Geometry</h3></div>${sculptSummary()}`
  right.innerHTML = `<div class="tabs sculpt-inspector-tabs">
    ${[['transform', 'Transform'], ['textures', 'Textures'], ['geometry', 'Geometry']].map(([key, label]) =>
      `<button type="button" data-action="sculpt-tab:${key}" class="${key === 'geometry' ? 'mobile ' : ''}${sculptInspectorTab === key ? 'active' : ''}"
        aria-pressed="${sculptInspectorTab === key}">${label}</button>`).join('')}</div>
    ${sculptInspectorTab === 'textures' ? sculptTextureInspector() : sculptInspectorTab === 'geometry' ? sculptSummary() : sculptInspector()}`
  if (input) right.querySelector(`[name="${CSS.escape(input)}"]`)?.focus({preventScroll: true})
  if (selector) right.querySelector(`#${CSS.escape(selector)}`)?.focus({preventScroll: true})
  syncSculptStage()
}

function syncSculptStage() {
  syncSculptTextureEditor()
  const mesh = doc.sculpt
  $('#sculpt-model-settings').disabled = !mesh
  for (const selector of ['#sculpt-export','#sculpt-export-glb']) $(selector).disabled = !mesh || Boolean(sculptDownload)
  const modelStatus=$('#sculpt-model-status')
  modelStatus.textContent=sculptModelMessage
  modelStatus.hidden=!sculptModelMessage
  $('#sculpt-png-settings').disabled = !mesh || !sculptGeometry || Boolean(sculptDownload)
  if ($('#sculpt-png-export').matches(':popover-open')) syncSculptPngFields()
  $('#sculpt-export').title = sculptDraft ? 'Export saved mesh. Unapplied transforms are excluded.' : 'Download Wavefront OBJ'
  const place = $('#project-menu [data-action="sculpt-place"]')
  place.disabled = Boolean(mesh) || importing
  const ready = Boolean(mesh && sculptGeometry)
  $('#sculpt-empty').hidden = Boolean(mesh)
  $('#sculpt-loading').hidden = !mesh || ready
  $('#sculpt-load-message').textContent = sculptReadError || 'Loading mesh…'
  $('#sculpt-retry').hidden = !sculptReadError
  $('#sculpt-viewport').hidden = !ready
  $('#sculpt-hint').hidden = !ready
  for (const control of document.querySelectorAll('.sculpt-bar [data-action]')) {
    control.disabled = !ready
    if (control.dataset.action.startsWith('sculpt-view:')) control.setAttribute('aria-pressed', String(control.dataset.action === 'sculpt-view:' + sculptView))
  }
  const projection = $('[data-action="sculpt-projection"]')
  projection.disabled = !ready || sculptView === 'uv'
  projection.setAttribute('aria-pressed', String(sculptProjection === 'perspective' && sculptView !== 'uv'))
  $('#sculpt-error').hidden = !sculptError
  $('#sculpt-error').textContent = sculptError
  if (ready) scheduleSculptRender()
}

const meshKey = mesh => mesh && JSON.stringify([mesh.asset, mesh.transform])

async function loadSculptGeometry(retry = false) {
  if (mode !== 'sculpt') return
  const mesh = doc.sculpt, key = meshKey(mesh), revision = doc.revision
  if (sculptLoad && !retry && sculptLoad.key === key && sculptLoad.revision === revision) return
  if (sculptGeometry?.key === key && !retry) return
  sculptLoad?.controller.abort()
  sculptLoad = null
  sculptGeometry = null
  sculptReadError = ''
  if (!mesh) { syncSculptStage(); return }
  const controller = new AbortController()
  sculptLoad = {controller, key, revision}
  syncSculptStage()
  try {
    const data = await request(`${projectPrefix}/mesh.json?revision=${revision}`, {signal: controller.signal})
    if (controller.signal.aborted || mode !== 'sculpt' || key !== meshKey(doc.sculpt)) return
    sculptGeometry = {data, key, asset: mesh.asset}
    if (mesh.asset !== sculptFrameAsset || !sculptFrame) fitSculpt(true)
    else frameSculptMesh()
    syncSculptStage()
  } catch (error) {
    if (!controller.signal.aborted) {
      sculptReadError = error.message || 'Could not load the mesh preview.'
      syncSculptStage()
    }
  } finally {
    if (sculptLoad?.controller === controller) sculptLoad = null
  }
}

function leaveSculpt() {
  sculptLoad?.controller.abort()
  sculptLoad = null
  sculptDownload?.abort()
  sculptModelMessage=''
  for (const selector of ['#sculpt-png-export','#sculpt-model-export']) {
    const popover=$(selector)
    if (popover.matches(':popover-open')) popover.hidePopover()
  }
  sculptPointers.clear()
  cancelSculptNativeFrame(true)
  clearSculptAtlas(sculptGpu)
  $('#sculpt-viewport').classList.remove('orbiting')
}

function rememberSculptEdit(input) {
  if (!input.closest('#sculpt-transform')) return false
  if (!doc.sculpt || !meshFields.includes(input.name)) return true
  sculptDraft ||= {revision: doc.revision, asset: doc.sculpt.asset, fields: {}}
  if (sculptDraft.revision === doc.revision && input.value !== '' && Number(input.value) === doc.sculpt.transform[input.name]) {
    delete sculptDraft.fields[input.name]
  } else {
    sculptDraft.fields[input.name] = input.value
  }
  if (!Object.keys(sculptDraft.fields).length) sculptDraft = null
  const apply = $('#sculpt-transform button[type="submit"]')
  apply.disabled = !sculptDraft || sculptDraft.revision !== doc.revision
  $('[data-action="sculpt-discard"]').hidden = !sculptDraft
  const remove = $('#inspector [data-action="sculpt-remove"]')
  if (remove) remove.disabled = Boolean(sculptDraft)
  sculptError = ''
  syncSculptStage()
  return true
}

async function applySculptTransform(form) {
  const draft = sculptDraft
  if (!draft || busy || draft.revision !== doc.revision || draft.asset !== doc.sculpt?.asset) return
  const fields = Object.fromEntries(Object.entries(draft.fields).map(([id, value]) => [id, value === '' ? NaN : Number(value)]))
  if (Object.values(fields).some(value => !Number.isFinite(value)) || fields.scale <= 0) {
    setSculptError('Enter finite values and a scale greater than zero.')
    return
  }
  for (const control of form.elements) control.disabled = true
  if (await apply([{op: 'set_mesh', ...fields}], draft.revision, setSculptError) && sculptDraft === draft) sculptDraft = null
  if (mode === 'sculpt') panels()
}

function setSculptError(message) {
  say(message)
  if (mode === 'sculpt') {
    sculptError = message
    syncSculptStage()
  }
}

function chooseSculptMesh(action) {
  if (busy || importing || drag) return
  const place = action === 'sculpt-place'
  if (place && doc.sculpt) return
  if (!place && hasMediaImportDrafts()) {
    setSculptError('Save or discard your unsaved drafts before opening a new project.')
    return
  }
  if (place) sculptPlace = {revision: doc.revision}
  const menu = $('#project-menu')
  if (menu.matches(':popover-open')) menu.hidePopover()
  $(place ? '#place-obj-file' : '#open-obj-file').click()
}

async function importSculptMesh(event, place) {
  const input = event.currentTarget, file = input.files[0], placement = sculptPlace
  input.value = ''
  if (place) sculptPlace = null
  if (!file || importing || busy || place && !placement) return
  if (!place && hasMediaImportDrafts()) {
    setSculptError('Save or discard your unsaved drafts before opening a new project.')
    return
  }
  if (place && (doc.sculpt || placement.revision!==doc.revision)) {
    setSculptError('The project changed while choosing the mesh. Review it and choose the file again.')
    return
  }
  const format=file.name.match(/\.(obj|glb)$/i)?.[1].toLowerCase()
  const binary=format==='glb'
  if (!format || !file.size || file.size>(binary?32*1024*1024:meshMaxBytes)) {
    setSculptError(binary?'Choose a nonempty GLB file of at most 32 MiB.':
      format==='obj'?'Choose a nonempty OBJ file of at most 8 MiB.':'Choose a .obj or .glb mesh file.')
    return
  }
  importing = true
  sculptError = ''
  const options = {method: 'POST', headers: {'Content-Type': binary?'model/gltf-binary':'text/plain', 'X-Liris-Filename': encodeURIComponent(file.name)}, body: file}
  try {
    if (!place) {
      const created = await request('/import-'+format, options)
      if (!/^\/projects\/[a-f0-9]{32}\/$/.test(created.url)) throw new Error('Studio did not return a valid project')
      if (hasMediaImportDrafts()) {
        setSculptError('The new mesh is in Projects. Save or discard your drafts before switching.')
        return
      }
      location.assign(created.url + boardHash('sculpt'))
    } else {
      busy = true
      connection('Placing mesh…')
      let placed = false
      try {
        await request(projectPrefix + '/place-'+format+'?' + new URLSearchParams(placement), options)
        placed = true
      } catch (error) {
        setSculptError(error.message)
      }
      await reloadState()
      if (placed && mode !== 'sculpt') changeView('sculpt', activeBoard().id, 'pushState')
      connection('Saved locally')
    }
  } catch (error) {
    setSculptError(error.message)
    if (place) connection('Disconnected', true)
  } finally {
    importing = false
    if (place) busy = false
    if (mode === 'sculpt') {
      if (place) panels()
      else syncSculptStage()
    }
  }
}

async function exportSculptModel(format) {
  if (!doc.sculpt || sculptDownload || mode!=='sculpt' || !['obj','glb'].includes(format)) return
  const controller=new AbortController(), revision=doc.revision
  sculptModelMessage=format==='glb'?'Preparing GLB…':'Preparing OBJ…'
  sculptDownload = controller
  sculptError = ''
  syncSculptStage()
  try {
    const response=await fetch(`${projectPrefix}/export.${format}?revision=${revision}`,{signal:controller.signal})
    if (response.status===409) throw Error('The project changed. Download again from the latest revision.')
    if (!response.ok) await jsonReply(response)
    const blob=await response.blob()
    if (controller.signal.aborted || sculptDownload!==controller || mode!=='sculpt') return
    const current=await readState(stateTag)
    if (controller.signal.aborted || sculptDownload!==controller || mode!=='sculpt') return
    if (current && current.next.revision>doc.revision) acceptState(current)
    if (doc.revision!==revision || current && current.next.revision!==revision)
      throw Error('The project changed. Download again from the latest revision.')
    const disposition=response.headers.get('Content-Disposition') ?? ''
    if (format==='glb' && (!blob.size || blob.type.split(';')[0]!=='model/gltf-binary' || !/^attachment\b/i.test(disposition)))
      throw Error('Studio did not return a binary glTF file.')
    const name=new RegExp('filename="([a-z0-9][a-z0-9._-]*[.]'+format+')"','i').exec(disposition)?.[1]
    saveDownload(blob,name || project.filename.replace(/\.svg$/i,'')+'.'+format)
    sculptModelMessage='Download started.'
  } catch (error) {
    if (!controller.signal.aborted) sculptModelMessage=error.message || 'Could not export the 3D model.'
  } finally {
    if (sculptDownload === controller) sculptDownload = null
    if (mode === 'sculpt') syncSculptStage()
  }
}

async function sculptAction(action, value) {
  if (action === 'sculpt-open' || action === 'sculpt-place') { chooseSculptMesh(action); return }
  if (mode !== 'sculpt') return
  if (action === 'sculpt-tab' && ['transform', 'textures', 'geometry'].includes(value)) {
    sculptInspectorTab = value
    panels()
    $(`[data-action="sculpt-tab:${value}"]`)?.focus({preventScroll: true})
  } else if (action === 'sculpt-texture-create' || action === 'sculpt-texture-paint') openSculptTextureEditor(action === 'sculpt-texture-create')
  else if (action === 'sculpt-texture-set') chooseSculptTexture()
  else if (action === 'sculpt-texture-remove') removeSculptTexture()
  else if (action === 'sculpt-texture-download') downloadSculptTexture()
  else if (action === 'sculpt-view' && ['shaded', 'color', 'wire', 'uv'].includes(value)) {
    sculptView = value
    syncSculptStage()
  } else if (action === 'sculpt-projection' && sculptView !== 'uv') {
    sculptProjection = sculptProjection === 'ortho' ? 'perspective' : 'ortho'
    syncSculptStage()
  } else if (action === 'sculpt-fit') fitSculpt()
  else if (action === 'sculpt-zoom') zoomSculpt(value === 'in' ? 1.2 : 1 / 1.2)
  else if (action === 'sculpt-retry') loadSculptGeometry(true)
  else if (action === 'sculpt-export') exportSculptModel(value || 'obj')
  else if (action === 'sculpt-discard') {
    sculptDraft = null
    sculptError = ''
    panels()
  } else if (action === 'sculpt-review' && sculptDraft?.asset === doc.sculpt?.asset) {
    sculptDraft.revision = doc.revision
    panels()
    $('#sculpt-transform [type=submit]')?.focus()
  } else if (action === 'sculpt-remove' && doc.sculpt && !sculptDraft && !busy) {
    sculptError = ''
    await apply([{op: 'remove_mesh'}], doc.revision, setSculptError)
  }
}

const dotMesh = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
const meshAxes = () => {
  const {azimuth, elevation} = sculptCamera, cy = Math.cos(azimuth), sy = Math.sin(azimuth)
  const cp = Math.cos(elevation), sp = Math.sin(elevation)
  return [[cy, 0, -sy], [-sy * sp, cp, -cy * sp], [sy * cp, sp, cy * cp]]
}
const meshLights = [[.436, .873, .218], [-.845, .507, .169], [.183, .365, -.913]]

function frameSculptMesh() {
  const {min, max} = sculptGeometry.data.bounds
  const center = max.map((value, i) => value / 2 + min[i] / 2)
  const radius = Math.hypot(...max.map((value, i) => value / 2 - min[i] / 2)) || 1
  sculptFrame = {center, radius, floor: (min[1] - center[1]) / radius}
  sculptFrameAsset = sculptGeometry.asset
}

function fitSculpt(resetOrbit = false) {
  if (!sculptGeometry) return
  if (resetOrbit || sculptView !== 'uv') frameSculptMesh()
  if (resetOrbit) {
    sculptCamera.azimuth = .63
    sculptCamera.elevation = .38
  }
  if (resetOrbit || sculptView !== 'uv') sculptCamera.zoom = 1
  if (resetOrbit || sculptView === 'uv') sculptCamera.uvZoom = 1
  scheduleSculptRender()
}

function zoomSculpt(factor) {
  if (!sculptGeometry) return
  const field = sculptView === 'uv' ? 'uvZoom' : 'zoom'
  sculptCamera[field] = Math.min(12, Math.max(.25, sculptCamera[field] * factor))
  scheduleSculptRender()
}

function orbitSculpt(dx, dy) {
  if (!sculptGeometry || sculptView === 'uv') return
  sculptCamera.azimuth = (sculptCamera.azimuth - dx) % (2 * Math.PI)
  sculptCamera.elevation = Math.min(1.54, Math.max(-1.54, sculptCamera.elevation + dy))
  scheduleSculptRender()
}

function setupSculptViewport() {
  const view = $('#sculpt-viewport')
  new ResizeObserver(scheduleSculptRender).observe(view)
  view.addEventListener('keydown', event => {
    if (event.ctrlKey || event.metaKey || event.altKey) return
    const arrows = {ArrowLeft: [-.12, 0], ArrowRight: [.12, 0], ArrowUp: [0, .12], ArrowDown: [0, -.12]}
    if (Object.hasOwn(arrows, event.key)) orbitSculpt(...arrows[event.key])
    else if (event.key === '+' || event.key === '=') zoomSculpt(1.2)
    else if (event.key === '-') zoomSculpt(1 / 1.2)
    else if (event.key === 'Home') fitSculpt()
    else return
    event.preventDefault()
    event.stopPropagation()
  })
  view.addEventListener('wheel', event => {
    if (!sculptGeometry || event.ctrlKey) return
    event.preventDefault()
    const delta = event.deltaY * (event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? 120 : 1)
    zoomSculpt(Math.exp(-Math.max(-180, Math.min(180, delta)) * .002))
  }, {passive: false})
  view.addEventListener('pointerdown', event => {
    if (event.button !== 0 || sculptPointers.size >= 2 || !sculptGeometry) return
    view.focus({preventScroll: true})
    sculptPointers.set(event.pointerId, [event.clientX, event.clientY])
    view.setPointerCapture(event.pointerId)
    view.classList.add('orbiting')
  })
  view.addEventListener('pointermove', event => {
    const previous = sculptPointers.get(event.pointerId)
    if (!previous) return
    const next = [event.clientX, event.clientY]
    sculptPointers.set(event.pointerId, next)
    if (sculptPointers.size === 2) {
      const other = [...sculptPointers.entries()].find(([id]) => id !== event.pointerId)[1]
      const distance = point => Math.hypot(point[0] - other[0], point[1] - other[1])
      if (distance(previous) > 1) zoomSculpt(distance(next) / distance(previous))
    } else orbitSculpt((next[0] - previous[0]) * .008, (next[1] - previous[1]) * .008)
  })
  const release = event => {
    sculptPointers.delete(event.pointerId)
    view.classList.toggle('orbiting', sculptPointers.size > 0)
  }
  for (const event of ['pointerup', 'pointercancel', 'lostpointercapture']) view.addEventListener(event, release)
  $('#sculpt-gl').addEventListener('webglcontextlost', event => {
    event.preventDefault()
    clearSculptAtlas(sculptGpu)
    sculptGpu = false
    scheduleSculptRender()
  })
  $('#sculpt-gl').addEventListener('webglcontextrestored', () => {
    sculptGpu = undefined
    scheduleSculptRender()
  })
}

function scheduleSculptRender() {
  if (mode !== 'sculpt' || !sculptGeometry || sculptRaf) return
  sculptRaf = requestAnimationFrame(() => {
    sculptRaf = 0
    if (mode === 'sculpt' && sculptGeometry) renderSculpt()
  })
}

const sculptAtlasSlots = 16
let sculptNativeFrame, sculptNativeRequest, sculptNativeTimer, sculptNativeFailure

function layoutSculptAtlas(textures, limit) {
  const ordered = textures.map((item, index) => ({...item, index})).sort((a, b) => b.height - a.height)
  const minWidth = Math.max(...ordered.map(item => item.width))
  const widths = new Set([minWidth, limit])
  for (let width = 1; width <= limit; width *= 2) if (width >= minWidth) widths.add(width)
  let best
  for (const width of widths) {
    const shelves = [], slots = []
    let height = 0, usedWidth = 0
    for (const item of ordered) {
      let shelf = shelves.find(row => row.width + item.width <= width)
      if (!shelf) {
        shelf = {width: 0, y: height}
        shelves.push(shelf)
        height += item.height
      }
      if (height > limit) break
      slots[item.index] = {...item, x: shelf.width, y: shelf.y}
      shelf.width += item.width
      usedWidth = Math.max(usedWidth, shelf.width)
    }
    const area = usedWidth * height
    if (height > limit || area > 25_165_824 || best && best.area <= area) continue
    best = {width: usedWidth, height, slots, area}
  }
  return best
}

function clearSculptAtlas(gpu) {
  if (!gpu?.atlas) return
  gpu.atlas.controller.abort()
  if (gpu.atlas.texture) gpu.gl.deleteTexture(gpu.atlas.texture)
  gpu.atlas = null
}

function sculptAtlas(gpu, textures) {
  const key = JSON.stringify(textures)
  if (gpu.atlas?.key === key) return gpu.atlas
  clearSculptAtlas(gpu)
  const {gl} = gpu
  const controller = new AbortController()
  const atlas = {key, controller, phase: 'loading'}
  gpu.atlas = atlas
  const layout = textures.length <= sculptAtlasSlots && layoutSculptAtlas(textures, gl.getParameter(gl.MAX_TEXTURE_SIZE))
  if (!layout || layout.slots.some(item => !pngAssetPath(item.asset))) {
    atlas.phase = 'fallback'
    return atlas
  }
  populateSculptAtlas(gpu, atlas, layout)
  return atlas
}

async function populateSculptAtlas(gpu, atlas, layout) {
  const {gl} = gpu, {signal} = atlas.controller
  const decoded = await Promise.allSettled(layout.slots.map(async item => {
    const response = await fetch(pngAssetPath(item.asset), {signal})
    if (!response.ok) throw Error('Texture unavailable')
    return createImageBitmap(await response.blob(), {colorSpaceConversion: 'none', premultiplyAlpha: 'premultiply'})
  }))
  try {
    if (signal.aborted || gl.isContextLost()) return
    if (decoded.some((entry, i) => entry.status !== 'fulfilled' ||
      entry.value.width !== layout.slots[i].width || entry.value.height !== layout.slots[i].height)) {
      atlas.phase = 'fallback'
      return
    }
    atlas.texture = gl.createTexture()
    gl.bindTexture(gl.TEXTURE_2D, atlas.texture)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
    gl.texStorage2D(gl.TEXTURE_2D, 1, gl.RGBA8, layout.width, layout.height)
    layout.slots.forEach((item, i) => gl.texSubImage2D(gl.TEXTURE_2D, 0, item.x, item.y, gl.RGBA, gl.UNSIGNED_BYTE, decoded[i].value))
    if (gl.getError() !== gl.NO_ERROR) {
      gl.deleteTexture(atlas.texture)
      atlas.texture = null
      atlas.phase = 'fallback'
      return
    }
    atlas.dimensions = [layout.width, layout.height]
    atlas.rects = new Float32Array(sculptAtlasSlots * 4)
    atlas.slots = layout.slots
    layout.slots.forEach((item, i) => atlas.rects.set([item.x, item.y, item.width, item.height], i * 4))
    atlas.phase = 'ready'
  } catch {
    if (atlas.texture) gl.deleteTexture(atlas.texture)
    atlas.texture = null
    atlas.phase = 'fallback'
  } finally {
    for (const entry of decoded) if (entry.status === 'fulfilled') entry.value.close()
    if (!signal.aborted) scheduleSculptRender()
  }
}

function bindSculptAtlas(gpu, atlas, materials) {
  const {gl, loc} = gpu
  gl.uniform1i(loc.textureCount, atlas?.slots.length || 0)
  if (!atlas) return
  if (atlas.materials !== materials) {
    atlas.materials = materials
    atlas.keys = new Int32Array(sculptAtlasSlots * 2)
    atlas.slots.forEach((item, i) => atlas.keys.set([materials.indexOf(item.material), item.tile], i * 2))
  }
  gl.activeTexture(gl.TEXTURE0)
  gl.bindTexture(gl.TEXTURE_2D, atlas.texture)
  gl.uniform1i(loc.surfaceAtlas, 0)
  gl.uniform2fv(loc.atlasSize, atlas.dimensions)
  gl.uniform2iv(loc.atlasKeys, atlas.keys)
  gl.uniform4fv(loc.atlasRects, atlas.rects)
}

function cancelSculptNativeFrame(forget = false) {
  clearTimeout(sculptNativeTimer)
  sculptNativeTimer = null
  sculptNativeRequest?.controller.abort()
  sculptNativeRequest = null
  if (forget) {
    sculptNativeFrame?.image.close()
    sculptNativeFrame = null
    sculptNativeFailure = null
  }
}

function requestSculptNativeFrame(width, height) {
  const scale = Math.min(1, 1280 / Math.max(width, height))
  const options = {revision: doc.revision, width: Math.max(1, Math.round(width * scale)), height: Math.max(1, Math.round(height * scale)),
    ...sculptCameraOptions(), background: 'transparent'}
  const key = new URLSearchParams(options).toString()
  if (sculptNativeRequest?.key === key) return key
  cancelSculptNativeFrame()
  if (sculptNativeFrame?.key === key || sculptNativeFailure === key) return key
  const controller = new AbortController()
  sculptNativeRequest = {key, controller}
  sculptNativeTimer = setTimeout(() => fetchSculptNativeFrame(key, options.revision, controller), 90)
  return key
}

async function fetchSculptNativeFrame(key, revision, controller) {
  const {signal} = controller
  try {
    const response = await fetch(`${projectPrefix}/sculpt.png?${key}`, {signal})
    if (!response.ok) throw Error('Texture preview unavailable')
    if (response.headers.get('Content-Type')?.split(';')[0] !== 'image/png') throw Error('Invalid texture preview')
    const image = await createImageBitmap(await response.blob())
    if (signal.aborted || mode !== 'sculpt' || doc.revision !== revision) {
      image.close()
      return
    }
    sculptNativeFrame?.image.close()
    sculptNativeFrame = {image, key, revision}
  } catch {
    if (!signal.aborted) sculptNativeFailure = key
  } finally {
    if (sculptNativeRequest?.controller === controller) sculptNativeRequest = null
    if (!signal.aborted) scheduleSculptRender()
  }
}

function sculptGL(canvas) {
  const gl = canvas.getContext('webgl2', {alpha: true, antialias: true, premultipliedAlpha: false})
  if (!gl) return false
  const program = gl.createProgram()
  function addShader(type, source) {
    const shader = gl.createShader(type)
    gl.shaderSource(shader, source)
    gl.compileShader(shader)
    const ok = gl.getShaderParameter(shader, gl.COMPILE_STATUS)
    if (ok) gl.attachShader(program, shader)
    gl.deleteShader(shader)
    return ok
  }
  const vertex = `#version 300 es
    layout(location=0) in vec3 point;
    layout(location=1) in vec3 normal;
    layout(location=2) in vec3 color;
    layout(location=3) in vec2 uv;
    layout(location=4) in float material;
    uniform vec3 rightAxis, upAxis, depthAxis;
    uniform vec2 fit;
    uniform float cameraDistance;
    uniform vec2 depthProjection;
    out vec3 baseColor, lightingNormal, edges;
    out vec2 textureUV;
    flat out int materialID;
    void main() {
      vec2 xy = vec2(dot(point,rightAxis), dot(point,upAxis)) * fit;
      float depth = dot(point,depthAxis);
      if (cameraDistance > 0.) {
        float w = cameraDistance - depth;
        gl_Position = vec4(xy, depthProjection.x*w + depthProjection.y, w);
      } else {
        gl_Position = vec4(xy, -depth*.07, 1.);
      }
      baseColor = color;
      textureUV = uv;
      materialID = int(material);
      lightingNormal = normal;
      int i = gl_VertexID % 3;
      edges = vec3(i == 0, i == 1, i == 2);
    }`
  const fragment = `#version 300 es
    precision highp float;
    precision highp int;
    in vec3 baseColor, lightingNormal, edges;
    in vec2 textureUV;
    flat in int materialID;
    uniform int pass, textureCount;
    uniform vec2 atlasSize;
    uniform ivec2 atlasKeys[${sculptAtlasSlots}];
    uniform vec4 atlasRects[${sculptAtlasSlots}];
    uniform sampler2D surfaceAtlas;
    out vec4 pixel;
    vec3 surfaceColor() {
      vec2 tileUV = floor(textureUV);
      if (textureCount == 0 || tileUV.x < 0. || tileUV.x >= 10. || tileUV.y < 0.) return baseColor;
      int tile = 1001 + int(tileUV.x) + 10 * int(tileUV.y);
      for (int i = 0; i < textureCount; ++i) {
        if (atlasKeys[i].x != materialID || atlasKeys[i].y != tile) continue;
        vec4 rect = atlasRects[i];
        vec2 uv = fract(textureUV);
        uv.y = 1. - uv.y;
        vec2 samplePoint = clamp(uv * rect.zw, vec2(.5), rect.zw - .5);
        vec4 rgba = texture(surfaceAtlas, (rect.xy + samplePoint) / atlasSize);
        return rgba.rgb + baseColor * (1. - rgba.a);
      }
      return baseColor;
    }
    void main() {
      if (pass == 0) {
        pixel = vec4(baseColor, .48);
      } else if (pass == 2) {
        vec3 aa = smoothstep(vec3(0.), fwidth(edges) * 1.35, edges);
        float strength = 1. - min(min(aa.x,aa.y),aa.z);
        if (strength < .05) discard;
        pixel = vec4(.62,.85,.94,strength);
      } else if (pass == 3) {
        pixel = vec4(surfaceColor(), 1.);
      } else {
        vec3 n = normalize(lightingNormal) * (gl_FrontFacing ? 1. : -1.);
        float key = max(0., dot(n, vec3(.436,.873,.218)));
        float fill = max(0., dot(n, vec3(-.845,.507,.169)));
        float rim = max(0., dot(n, vec3(.183,.365,-.913)));
        pixel = vec4(surfaceColor() * (.32 + .54*key + .19*fill + .17*rim), 1.);
      }
    }`
  if (!addShader(gl.VERTEX_SHADER, vertex) || !addShader(gl.FRAGMENT_SHADER, fragment)) { gl.deleteProgram(program); return false }
  gl.linkProgram(program)
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) { gl.deleteProgram(program); return false }
  return {gl, program, mesh: gl.createBuffer(), grid: gl.createBuffer(),
    loc: Object.fromEntries(['rightAxis', 'upAxis', 'depthAxis', 'fit', 'pass', 'cameraDistance', 'depthProjection',
      'textureCount', 'atlasSize', 'atlasKeys', 'atlasRects', 'surfaceAtlas'].map(name => [name, gl.getUniformLocation(program,
        name === 'atlasKeys' || name === 'atlasRects' ? name + '[0]' : name)]))}
}

function sculptGrid(frame) {
  const grid = []
  for (let step = -10; step <= 10; step++) {
    const p = step / 5, color = step === 0 ? [.47,.59,.66] : [.32,.39,.46]
    for (const point of [[p,frame.floor,-2], [p,frame.floor,2], [-2,frame.floor,p], [2,frame.floor,p]]) {
      grid.push(...point, 0, 1, 0, ...color)
    }
  }
  return grid
}

function sculptPosition(point) {
  return point.map((value, axis) => (value - sculptFrame.center[axis]) / sculptFrame.radius)
}

function drawSculptGL(gpu, width, height, axes, scale, atlas) {
  const {gl, program, loc} = gpu
  const data = sculptGeometry.data
  const materialColors=doc.sculpt.material_colors
  if (gpu.data !== data || gpu.frame !== sculptFrame || gpu.materialColors!==materialColors) {
    const vertices = new Float32Array(data.triangles.length * 36)
    const positions = data.positions.map(sculptPosition)
    const palette = data.materials.map((_,index)=>sculptMaterialColor(index))
    let offset = 0
    for (let i = 0; i < data.triangles.length; i++) {
      const material = data.material_indices[i] || 0
      const color = palette[material] ?? meshColors[0]
      for (const index of data.triangles[i]) {
        vertices.set(positions[index], offset)
        vertices.set(data.normals[index], offset + 3)
        vertices.set(color, offset + 6)
        vertices.set(data.uvs[index], offset + 9)
        vertices[offset + 11] = material
        offset += 12
      }
    }
    const grid = sculptGrid(sculptFrame)
    gl.bindBuffer(gl.ARRAY_BUFFER, gpu.mesh)
    gl.bufferData(gl.ARRAY_BUFFER, vertices, gl.STATIC_DRAW)
    gl.bindBuffer(gl.ARRAY_BUFFER, gpu.grid)
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(grid), gl.STATIC_DRAW)
    gpu.data = data
    gpu.frame = sculptFrame
    gpu.materialColors=materialColors
    gpu.gridCount = grid.length / 9
  }
  gl.viewport(0, 0, width, height)
  gl.clearColor(0, 0, 0, 0)
  gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT)
  gl.useProgram(program)
  bindSculptAtlas(gpu, atlas, data.materials)
  gl.uniform3fv(loc.rightAxis, axes[0])
  gl.uniform3fv(loc.upAxis, axes[1])
  gl.uniform3fv(loc.depthAxis, axes[2])
  gl.uniform2f(loc.fit, scale * 2 / width, scale * 2 / height)
  gl.uniform1f(loc.cameraDistance, sculptProjection === 'perspective' ? sculptPerspectiveDistance : 0)
  gl.uniform2f(loc.depthProjection, (sculptFar + sculptNear) / (sculptFar - sculptNear), -2 * sculptFar * sculptNear / (sculptFar - sculptNear))
  gl.enable(gl.BLEND)
  gl.blendFuncSeparate(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA, gl.ONE, gl.ONE_MINUS_SRC_ALPHA)
  gl.enable(gl.DEPTH_TEST)
  gl.depthFunc(gl.LEQUAL)
  const draw = (buffer, pass, mode, count) => {
    gl.bindBuffer(gl.ARRAY_BUFFER, buffer)
    for (let i = 0; i < 3; i++) {
      gl.enableVertexAttribArray(i)
      gl.vertexAttribPointer(i, 3, gl.FLOAT, false, pass === 0 ? 36 : 48, i * 12)
    }
    if (pass === 0) {
      gl.disableVertexAttribArray(3)
      gl.disableVertexAttribArray(4)
    } else {
      gl.enableVertexAttribArray(3)
      gl.enableVertexAttribArray(4)
      gl.vertexAttribPointer(3, 2, gl.FLOAT, false, 48, 36)
      gl.vertexAttribPointer(4, 1, gl.FLOAT, false, 48, 44)
    }
    gl.uniform1i(loc.pass, pass)
    gl.drawArrays(mode, 0, count)
  }
  gl.depthMask(false)
  draw(gpu.grid, 0, gl.LINES, gpu.gridCount)
  gl.depthMask(true)
  const count = data.triangles.length * 3
  if (sculptView === 'wire') {
    gl.colorMask(false, false, false, false)
    draw(gpu.mesh, 1, gl.TRIANGLES, count)
    gl.colorMask(true, true, true, true)
    draw(gpu.mesh, 2, gl.TRIANGLES, count)
  } else draw(gpu.mesh, sculptView === 'color' ? 3 : 1, gl.TRIANGLES, count)
}

function drawSculptCPU(ctx, width, height, axes, scale) {
  const {triangles, positions, normals, materials: names, material_indices: materials} = sculptGeometry.data
  const palette = names.map((_,index)=>sculptMaterialColor(index))
  const project = point => {
    const depth = dotMesh(point, axes[2])
    const factor = sculptProjection === 'perspective' ? scale / Math.max(sculptNear, sculptPerspectiveDistance - depth) : scale
    return [width / 2 + dotMesh(point, axes[0]) * factor, height / 2 - dotMesh(point, axes[1]) * factor, depth]
  }
  const grid = sculptGrid(sculptFrame)
  ctx.lineWidth = 1
  ctx.strokeStyle = '#63778460'
  ctx.beginPath()
  for (let i = 0; i < grid.length; i += 18) {
    const [x, y] = project(grid.slice(i, i + 3)), [a, b] = project(grid.slice(i + 9, i + 12))
    ctx.moveTo(x, y)
    ctx.lineTo(a, b)
  }
  ctx.stroke()
  const points = positions.map(point => project(sculptPosition(point)))
  const faces = []
  const step = Math.max(1, Math.ceil(triangles.length / 20000))
  for (let i = 0; i < triangles.length; i += step) {
    const face = triangles[i]
    faces.push({face, material: materials[i] || 0, depth: face.reduce((sum, index) => sum + points[index][2], 0)})
  }
  faces.sort((a, b) => a.depth - b.depth)
  for (const {face, material} of faces) {
    const [a, b, c] = face.map(index => points[index])
    const normal = [0, 1, 2].map(axis => face.reduce((sum, index) => sum + normals[index][axis], 0))
    const length = Math.hypot(...normal) || 1
    const sign = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]) > 0 ? -1 : 1
    const n = normal.map(value => value * sign / length)
    const light = sculptView === 'color' ? 1 : .32 + meshLights.reduce((sum, vector, i) => sum + [.54,.19,.17][i] * Math.max(0, dotMesh(n, vector)), 0)
    const color = (palette[material] ?? meshColors[0]).map(value => Math.round(value * light * 255))
    ctx.fillStyle = 'rgb(' + color.join(',') + ')'
    ctx.strokeStyle = sculptView === 'wire' ? '#9acfe3' : ctx.fillStyle
    ctx.beginPath()
    ctx.moveTo(...a.slice(0, 2))
    ctx.lineTo(...b.slice(0, 2))
    ctx.lineTo(...c.slice(0, 2))
    ctx.closePath()
    if (sculptView !== 'wire') ctx.fill()
    ctx.stroke()
  }
  return step > 1
}

function drawSculptUV(ctx, width, height, dpr) {
  const {uvs, triangles} = sculptGeometry.data
  let box = sculptGeometry.uvBox
  if (!box) {
    box = [0, 0, 1, 1]
    for (const [u, v] of uvs) {
      box[0] = Math.min(box[0], u)
      box[1] = Math.min(box[1], v)
      box[2] = Math.max(box[2], u)
      box[3] = Math.max(box[3], v)
    }
    sculptGeometry.uvBox = box
  }
  const center = [box[0] / 2 + box[2] / 2, box[1] / 2 + box[3] / 2]
  const scale = .83 * Math.min(width / (box[2] - box[0]), height / (box[3] - box[1])) * sculptCamera.uvZoom
  const x = u => width / 2 + (u - center[0]) * scale
  const y = v => height / 2 - (v - center[1]) * scale
  const bounds = [center[0] - width / (2 * scale), center[1] - height / (2 * scale),
    center[0] + width / (2 * scale), center[1] + height / (2 * scale)]
  const step = Math.max(1, Math.ceil(36 * dpr / scale))
  ctx.fillStyle = '#4a80a128'
  ctx.fillRect(x(0), y(1), scale, scale)
  ctx.lineWidth = dpr
  ctx.strokeStyle = '#6377847d'
  ctx.fillStyle = '#b9cdd7'
  ctx.font = `${11 * dpr}px monospace`
  ctx.beginPath()
  for (let i = Math.ceil(bounds[0] / step) * step, count = 0; i <= bounds[2] && count < 300; i += step, count++) {
    ctx.moveTo(x(i), 0)
    ctx.lineTo(x(i), height)
    ctx.fillText(String(i), x(i) + 4 * dpr, height - 9 * dpr)
  }
  for (let i = Math.ceil(bounds[1] / step) * step, count = 0; i <= bounds[3] && count < 300; i += step, count++) {
    ctx.moveTo(0, y(i))
    ctx.lineTo(width, y(i))
    ctx.fillText(String(i), 6 * dpr, y(i) - 4 * dpr)
  }
  ctx.stroke()
  ctx.strokeStyle = '#8bd8eecb'
  ctx.lineWidth = Math.max(1, dpr * .8)
  ctx.beginPath()
  for (const [a, b, c] of triangles) {
    ctx.moveTo(x(uvs[a][0]), y(uvs[a][1]))
    ctx.lineTo(x(uvs[b][0]), y(uvs[b][1]))
    ctx.lineTo(x(uvs[c][0]), y(uvs[c][1]))
    ctx.closePath()
  }
  ctx.stroke()
  if (scale >= 64 * dpr) {
    for (let u = Math.max(0, Math.floor(bounds[0])); u <= Math.min(9, bounds[2]); u++) {
      for (let v = Math.max(0, Math.floor(bounds[1])), count = 0; v <= bounds[3] && count < 300; v++, count++) {
        const label = String(1001 + u + v * 10), left = x(u) + 6 * dpr, top = y(v + 1) + 5 * dpr
        ctx.fillStyle = '#151e2ae8'
        ctx.fillRect(left, top, ctx.measureText(label).width + 8 * dpr, 16 * dpr)
        ctx.fillStyle = '#cfe2eb'
        ctx.fillText(label, left + 4 * dpr, top + 12 * dpr)
      }
    }
  }
}

function renderSculpt() {
  const view = $('#sculpt-viewport'), axis = $('#sculpt-axis')
  if (view.hidden || !sculptFrame) return
  const uv = sculptView === 'uv', glCanvas = $('#sculpt-gl'), cpuCanvas = $('#sculpt-cpu')
  if (!uv && sculptGpu === undefined) sculptGpu = sculptGL(glCanvas)
  const textures = !uv && sculptView !== 'wire' ? sculptTextures() : []
  const atlas = sculptGpu && textures.length ? sculptAtlas(sculptGpu, textures) : null
  if (!sculptTextures().length) clearSculptAtlas(sculptGpu)
  const waiting = atlas?.phase === 'loading'
  const native = textures.length && (!sculptGpu || atlas?.phase === 'fallback')
  const gpu = !uv && !waiting && !native && sculptGpu
  glCanvas.hidden = !gpu
  cpuCanvas.hidden = Boolean(gpu)
  axis.toggleAttribute('hidden', uv)
  const canvas = gpu ? glCanvas : cpuCanvas
  const dpr = Math.min(2, devicePixelRatio || 1)
  const width = Math.max(1, Math.round(view.clientWidth * dpr)), height = Math.max(1, Math.round(view.clientHeight * dpr))
  const nativeKey = native ? requestSculptNativeFrame(width, height) : null
  if (!native && (sculptNativeRequest || sculptNativeFrame)) cancelSculptNativeFrame(true)
  if (canvas.width !== width) canvas.width = width
  if (canvas.height !== height) canvas.height = height
  const axes = meshAxes()
  const scale = sculptCamera.zoom * (sculptProjection === 'perspective'
    ? height * .5 / Math.tan(sculptHalfFov) : Math.min(width, height) * .40)
  let sampled = false
  if (gpu) drawSculptGL(gpu, width, height, axes, scale, atlas?.phase === 'ready' ? atlas : null)
  else {
    const ctx = canvas.getContext('2d')
    if (ctx) {
      ctx.clearRect(0, 0, width, height)
      if (uv) drawSculptUV(ctx, width, height, dpr)
      else if (native) {
        const frame = sculptNativeFrame
        if (frame?.revision === doc.revision) ctx.drawImage(frame.image, 0, 0, width, height)
      } else if (!waiting) sampled = drawSculptCPU(ctx, width, height, axes, scale)
    }
  }
  for (let i = 0; !uv && i < 3; i++) {
    const group = axis.children[i], line = group.firstElementChild, text = line.nextElementSibling
    const x = 36 + axes[0][i] * 21, y = 36 - axes[1][i] * 21
    line.setAttribute('x2', x)
    line.setAttribute('y2', y)
    text.setAttribute('x', 36 + axes[0][i] * 28)
    text.setAttribute('y', 36 - axes[1][i] * 28)
  }
  const hint = $('#sculpt-hint')
  const message = uv ? 'UV coordinates · Scroll or pinch to zoom' : 'Drag to orbit · Scroll or pinch to zoom'
  let status = ''
  if (waiting) status = 'Loading textures…'
  else if (native) status = sculptNativeFrame?.key === nativeKey ? 'Native texture preview'
    : sculptNativeFailure === nativeKey ? 'Texture preview unavailable' : 'Rendering texture preview…'
  else if (!uv && !gpu) status = sampled ? 'Simplified preview' : 'Software preview'
  const hintText = status ? `${message} · ${status}` : message
  if (hint.textContent !== hintText) hint.textContent = hintText
}

function panels() {
  syncPaletteImport()
  rememberVideoDetails()
  const left = $('#layers'), right = $('#inspector')
  const focused = document.activeElement
  const previousFill = right.querySelector('[data-gradient-form]')
  const openGradientGeometry = previousFill?.querySelector('.gradient-geometry')?.open
  const gradientFocus = focused?.closest('[data-gradient-form]') && focused.name
  const previousStroke = right.querySelector('[data-stroke-style]')
  const strokeOpen = previousStroke?.closest('.stroke-controls')?.open
  const strokeFocus = focused?.closest('[data-stroke-style]') && focused.name
  const appearanceForm = focused?.closest('[data-node-appearance]')
  const appearanceField = appearanceForm && focused.name
  const audioForm = focused?.closest('[data-audio-edit]')
  const audioField = audioForm && (focused.name || (focused.type === 'submit' ? 'submit' : null))
  const waveformFocus = focused?.closest('#audio-lanes') && focused.dataset.action
  const precisionOpen = right.querySelector('.audio-precision')?.open
  const layerAction = focused?.dataset.action
  const clipFocus = focused?.dataset.clip
  const layerPanel = layerAction ? focused.closest('aside') : null
  const previousEditor = right.querySelector('.affine-editor[open] form')?.dataset.transform
  const transformFocus = focused?.closest('form[data-transform]') && (focused.name || 'submit')
  const maskFocus = focused?.closest('.photo-layer-mask') ? focused.id : ''
  const maskFocusLayer = displayedLayer()?.id
  const adjustmentForm = focused?.closest('[data-raster-adjust]')
  const adjustmentFocus = adjustmentForm ? focused.id || focused.value : null
  const hintFocus = focused?.id === 'video-keep-area' ? focused.id : focused?.closest('[data-video-hints], [data-video-path]') && focused.id
  const colorDetails = right.querySelector('.canvas-colors')
  if (colorDetails) {
    projectColorsOpen = colorDetails.open
    colorExportOpen=colorDetails.querySelector('#project-color-export')?.open ?? false
  }
  const colorFocus = focused?.closest('.canvas-colors') && focused.id
  const prototypeDetails = right.querySelector('.canvas-prototype')
  if (prototypeDetails) prototypeSections.set(prototypeDetails.dataset.prototypeBoard,prototypeDetails.open)
  const prototypeFocus = focused?.closest('.canvas-prototype') && focused.id
  const frameItemDetails = right.querySelector('.canvas-frame-items')
  if (frameItemDetails) {
    if (frameItemDetails.open) canvasFrameItemsOpen.add(frameItemDetails.dataset.frameItems)
    else canvasFrameItemsOpen.delete(frameItemDetails.dataset.frameItems)
  }
  const gridDetails = right.querySelector('#canvas-frame-grid-tracks')
  if (gridDetails) canvasGridDetails.set(gridDetails.closest('form').dataset.id,gridDetails.open)
  const frameFocus = focused?.closest('#canvas-frame-form, .canvas-frame-items') && focused.id
  const videoForm = focused?.closest('[data-video-settings], [data-video-key], [data-video-span], [data-video-shape]')
  const videoField = videoForm && (focused.name || (focused.type === 'submit' ? 'submit' : null))
  const linkPickerLayer = focused?.id === 'video-link-clip' ? focused.closest('#video-link')?.dataset.layerId : null
  const scroll = [left.scrollTop, right.scrollTop]
  if (mode === 'sculpt') {
    sculptPanels(left, right, focused)
  } else if (mode === 'docs') {
    syncSheetsWorkspace()
    if (docsView === 'sheets') renderSheets()
    else if (docsView==='slides') renderSlides(left,right)
    else renderDocs()
  } else if (mode === 'audio') {
    left.innerHTML = audioList()
    right.innerHTML = `<div class="tabs"><button data-action="tab:design" class="${tab === 'design' ? 'active' : ''}">Clip</button>
      <button data-action="tab:layers" class="mobile ${tab === 'layers' ? 'active' : ''}">Clips</button></div>
      ${tab === 'layers' ? audioList() : audioInspector()}`
    renderAudioLanes()
    const precision = right.querySelector('.audio-precision')
    if (precision && precisionOpen) precision.open = true
    if (audioField) {
      const form = right.querySelector(`[data-audio-edit="${CSS.escape(audioForm.dataset.audioEdit)}"]`)
      if (form?.dataset.id === audioForm.dataset.id) {
        form.querySelector(audioField === 'submit' ? '[type=submit]' : `[name="${CSS.escape(audioField)}"]`)?.focus({preventScroll: true})
      }
    }
    if (waveformFocus) $('#audio-lanes').querySelector(`[data-action="${CSS.escape(waveformFocus)}"]`)?.focus({preventScroll: true})
  } else if (mode === 'canvas') {
    const board = activeBoard(), layer = displayedLayer(), group = groups.get(focusedGroup)
    const editable = Boolean(typePanelLayer(layer))
    if (tab === 'type' && !editable || tab === 'frame' && !group) tab = 'design'
    left.innerHTML = boardList(board)
    right.innerHTML = `<div class="tabs">
      <button data-action="tab:design" class="${tab === 'design' ? 'active' : ''}">Artboard</button>
      <button data-action="tab:layers" class="${tab === 'layers' ? 'active' : ''}">Layers</button>
      ${group ? `<button data-action="tab:frame" class="${tab === 'frame' ? 'active' : ''}">Frame</button>` : ''}
      ${editable ? `<button data-action="tab:type" class="${tab === 'type' ? 'active' : ''}">Text</button>` : ''}
    </div>` + (tab === 'layers' ? groupTools() + list() : tab === 'frame' ? canvasFrameInspector(group) : tab === 'type' ? (layer.typography ? typeInspector(layer) : ordinaryPathTypeInspector(layer)) : boardInspector(board)) + recoverCanvasFrameDrafts()
  } else if (mode === 'video') {
    left.innerHTML = `<div class="panelhead"><h3>Layers</h3></div>${list()}`
    right.innerHTML = `<div class="tabs">
      <button data-action="tab:design" class="${tab === 'design' ? 'active' : ''}">Animation</button>
      <button data-action="tab:layers" class="mobile ${tab === 'layers' ? 'active' : ''}">Layers</button>
    </div>${tab === 'layers' ? list() : videoInspector()}`
    renderVideoMarkers()
    updateVideoTransport()
    updateVideoWav()
  } else {
    left.innerHTML = `<div class="panelhead"><h3>Layers</h3>${layerControls()}</div>
    <div class="boardname">${icon('chevron-down')}${icon('frame')}<span>${escape(project.name)}</span></div>${mode === 'photo' ? photoTools() : ''}${groupTools()}${list()}`
  right.innerHTML = `<div class="tabs">
    <button data-action="tab:design" class="${tab === 'design' ? 'active' : ''}">Design</button>
    <button data-action="tab:layers" class="mobile ${tab === 'layers' ? 'active' : ''}">Layers</button>
  </div>` + (tab === 'layers' ? layerControls() + (mode === 'photo' ? photoTools() : '') + groupTools() + list()
    : (mode === 'photo' ? `<div class="mobile photo-mobile">${photoTools()}</div>` : '')
      + (focusedGroup ? groupProperties(groups.get(focusedGroup)) : properties(displayedLayer())))
  }
  const nextFill = right.querySelector('[data-gradient-form]')
  if (nextFill && nextFill.dataset.gradientForm === previousFill?.dataset.gradientForm) {
    const geometry = nextFill.querySelector('.gradient-geometry')
    if (geometry && openGradientGeometry) geometry.open = true
    if (gradientFocus) nextFill.querySelector(`[name="${CSS.escape(gradientFocus)}"]:enabled`)?.focus({preventScroll: true})
  }
  const nextStroke = right.querySelector('[data-stroke-style]')
  if (nextStroke && nextStroke.dataset.strokeStyle === previousStroke?.dataset.strokeStyle) {
    nextStroke.closest('.stroke-controls').open = strokeOpen
    if (strokeFocus) nextStroke.querySelector(`[name="${CSS.escape(strokeFocus)}"]:enabled`)?.focus({preventScroll: true})
  }
  if (appearanceField) {
    const next = right.querySelector('[data-node-appearance]')
    if (next?.dataset.nodeAppearance === appearanceForm.dataset.nodeAppearance) {
      next.querySelector(`[name="${CSS.escape(appearanceField)}"]:enabled`)?.focus({preventScroll: true})
    }
  }
  const newEditor = right.querySelector('.affine-editor')
  if (previousEditor && newEditor?.querySelector('form').dataset.transform === previousEditor) {
    newEditor.open = true
    if (transformFocus) {
      const input = transformFocus === 'submit' ? newEditor.querySelector('[type=submit]')
        : newEditor.querySelector(`[name="${transformFocus}"]`)
      input?.focus({preventScroll: true})
    }
  }
  if (clipFocus) right.querySelector(`[data-clip="${CSS.escape(clipFocus)}"]:enabled`)?.focus({preventScroll: true})
  if (maskFocus && maskFocusLayer === displayedLayer()?.id) {
    right.querySelector(`#${CSS.escape(maskFocus)}:enabled`)?.focus({preventScroll: true})
  }
  const nextAdjustment = right.querySelector('[data-raster-adjust]')
  if (adjustmentFocus && nextAdjustment?.dataset.rasterAdjust === adjustmentForm.dataset.rasterAdjust) {
    const exact = nextAdjustment.querySelector(`[id="${CSS.escape(adjustmentFocus)}"]:enabled, [value="${CSS.escape(adjustmentFocus)}"]:enabled`)
    const replacement = exact || nextAdjustment.querySelector('button[value="apply"]:enabled')
    replacement?.focus({preventScroll: true})
  }
  if (videoField) {
    const selector = videoForm.hasAttribute('data-video-span') ? '[data-video-span]'
      : videoForm.hasAttribute('data-video-settings') ? '[data-video-settings]'
        : videoForm.hasAttribute('data-video-shape') ? '[data-video-shape]' : '[data-video-key]'
    const latest = right.querySelector(selector)
    if (latest && latest.dataset.videoSpan === videoForm.dataset.videoSpan
      && latest.dataset.videoKey === videoForm.dataset.videoKey && latest.dataset.videoShape === videoForm.dataset.videoShape
      && latest.dataset.frame === videoForm.dataset.frame) {
      const selector = videoField === 'submit' ? 'button[type=submit]' : `[name="${CSS.escape(videoField)}"]`
      latest.querySelector(selector)?.focus({preventScroll: true})
    }
  }
  if (frameFocus) $('#' + frameFocus)?.focus({preventScroll:true})
  if (prototypeFocus) $('#' + prototypeFocus)?.focus({preventScroll:true})
  if (colorFocus) $('#' + colorFocus)?.focus({preventScroll:true})
  if (hintFocus) $('#' + hintFocus)?.focus({preventScroll: true})
  if (linkPickerLayer && $('#video-link')?.dataset.layerId === linkPickerLayer) {
    $('#video-link-clip')?.focus({preventScroll: true})
  }
  left.scrollTop = scroll[0]
  right.scrollTop = scroll[1]
  if (layerPanel) {
    const controls = layerPanel.querySelector('.layer-controls')
    const replacement = layerPanel.querySelector(`[data-action="${CSS.escape(layerAction)}"]:enabled`)
      || (focused.closest('.layer-controls') ? controls?.querySelector('button:enabled') || controls : null)
    replacement?.focus({preventScroll: true})
  }
  const count = mode === 'canvas' ? artboards().length : mode === 'audio' ? (audioView === 'beats' ? sequenceState().patterns.length : audioClips().length) : mode === 'docs' ? (docsView === 'sheets' ? workbookSheets().length : docsView==='slides' ? deckSlides().length : paragraphs().length) : mode === 'sculpt' ? Number(Boolean(doc.sculpt)) : doc.layers.length
  const item = mode === 'canvas' ? 'artboard' : mode === 'audio' ? (audioView === 'beats' ? 'pattern' : 'clip') : mode === 'docs' ? (docsView === 'sheets' ? 'sheet' : docsView==='slides' ? 'slide' : 'paragraph') : mode === 'sculpt' ? 'mesh' : 'layer'
  $('#count').textContent = `${count} ${item}${count === 1 ? '' : item === 'mesh' ? 'es' : 's'}`
  syncBoard()
  $('#rev').textContent = `Local · r${String(doc.revision).padStart(3, '0')}`
  syncArrange()
  syncTypeDialog()
  updateOnionControls()
}

function svgEl(name, attrs) {
  const node = document.createElementNS('http://www.w3.org/2000/svg', name)
  for (const [key, value] of Object.entries(attrs)) node.setAttribute(key, value)
  return node
}

function artwork(layer, attributes = {}, dashBudget) {
  const {x, y, width, height} = layer
  if (layer.kind === 'raster') {
    const brush = drag?.brush
    if (brush?.canvas && brush.layer.id === layer.id && (!brush.layerMask?.feather || brush.featherPreviewVisible)) {
      const surface = svgEl('foreignObject', {x, y, width, height, opacity: layer.opacity,
        'data-layer': layer.id, 'data-brush-preview': '', 'pointer-events': 'none'})
      surface.append(brush.canvas)
      return surface
    }
    let cached = rasterNodes.get(layer.id)
    const requested = layer.sequenceAsset ?? layer.raster.asset
    const prefetched = layer.sequenceAsset && sequenceCache.get(requested)
    if (prefetched) {
      sequenceCache.delete(requested)
      sequenceCache.set(requested, prefetched)
    }
    const hold = playback && layer.sequenceAsset && !prefetched && sequencePending.has(requested)
      && cached?.sequenced && cached.node.isConnected
    if (hold) sequenceAwaiting.add(requested)
    const asset = hold ? cached.asset : requested
    const nativeHref = pngAssetPath(asset)
    const reuse = cached?.asset === asset && (cached.href === nativeHref || cached.href === prefetched?.url)
    const href = hold || reuse ? cached.href : prefetched?.url || nativeHref
    if (!cached || cached.asset !== asset || cached.href !== href) {
      const node = svgEl('image', {preserveAspectRatio: 'none'})
      if (href) node.setAttribute('href', href)
      node.addEventListener('error', () => {
        if (node.isConnected) say(`Could not load ${title(layer)}`)
      })
      cached = {asset, href, node, sequenced: Boolean(layer.sequenceAsset)}
      rasterNodes.set(layer.id, cached)
    }
    cached.sequenced = Boolean(layer.sequenceAsset)
    const {node} = cached
    node.removeAttribute('transform')
    node.removeAttribute('mask')
    for (const [key, value] of Object.entries({x, y, width, height, opacity: layer.opacity, 'data-layer': layer.id})) {
      node.setAttribute(key, value)
    }
    node.toggleAttribute('data-locked', layer.locked)
    if (layer.sequenceAsset) node.dataset.sequenceAsset = asset
    else delete node.dataset.sequenceAsset
    return node
  }
  const common = {fill: layer.fill, opacity: layer.opacity, 'data-layer': layer.id}
  if (layer.locked) common['data-locked'] = ''
  if (layer.stroke && layer.stroke !== 'none') {
    common.stroke = layer.stroke
    common['stroke-width'] = layer.stroke_width
  }
  Object.assign(common, attributes)
  if (common.stroke && common.stroke !== 'none' && layer.stroke_style && !Object.hasOwn(attributes, 'stroke-dasharray')) {
    const measure = layer.stroke_style.dashes?.length ? strokePathMeasure(layer) : null
    Object.assign(common, strokeSvgStyle(layer.stroke_style, measure, dashBudget))
  }
  if (layer.kind === 'ellipse') return svgEl('ellipse', {...common, cx: x + width / 2, cy: y + height / 2, rx: width / 2, ry: height / 2})
  if (layer.kind === 'path') return svgEl('path', {...common, d: layer.d, 'fill-rule': layer.fill_rule || 'nonzero',
    transform: `translate(${x} ${y}) scale(${width / layer.view_width} ${height / layer.view_height})`})
  return svgEl('rect', {...common, x, y, width, height})
}

function scene(art, draft) {
  sequenceWanted.clear()
  sequenceAwaiting.clear()
  const transformFor = node => {
    const delta = drag?.handle?.delta
    if (!delta || node.id !== drag.id) return node.transform
    return matrixValues(delta.multiply(new DOMMatrix(node.transform || undefined)))
  }
  const defs = svgEl('defs', {})
  const targets = new Map()
  const place = (node, transform) => {
    if (transform) {
      const local = node.getAttribute('transform')
      node.setAttribute('transform', local ? svgMatrix(transform) + ' ' + local : svgMatrix(transform))
    }
    return node
  }
  const paintId = mode === 'draw' ? displayedLayer()?.id : null
  const paintDraft = gradientDrafts.get(paintId)
  const showPaintDraft = paintDraft && !gradientStatus(paintDraft)
  const lineDraft = strokeDrafts.get(paintId)
  const draftStroke = lineDraft && lineDraft.revision === doc.revision &&
    strokeStyleValue({...strokeStyleFields(layers.get(paintId)), ...lineDraft.fields}).style
  const dashBudget = {remaining: strokeDashPreviewBudget}
  const poseDraft = mode === 'video' && !playback ? currentVideoKeyDraft() : null
  const layerAtFrame = id => {
    let layer = draft?.id === id ? draft : layers.get(id)
    if (id === paintId) {
      if (showPaintDraft) layer = paintDraft.kind === 'solid' ? {...layer, fill: paintDraft.solid, gradient: undefined}
        : {...layer, gradient: paintDraft.gradient, fill: paintDraft.gradient.stops[0].color}
      if (draftStroke) layer = {...layer, stroke_style: draftStroke}
    }
    if (mode !== 'video') return layer
    if (!videoSpanContains(layer, videoFrame)) {
      const sequence = layer.raster?.sequence
      if (sequence && layer.visible && layer.span.start - videoFrame <= 2 && videoFrame < layer.span.start) {
        const index = layer.span.start - sequence.start
        prefetchSequenceAsset(sequence.frames[index])
        prefetchSequenceAsset(sequence.frames[index + 1])
      }
      return {...layer, visible: false, videoInactive: true}
    }
    return videoLayerPose(sampleVideoLayer(sequenceRasterFrame(layer), poseDraft?.id === id ? poseDraft : null, !playback && videoLayer()?.id === id))
  }
  const filled = (layer, attrs = {}) => {
    const layerMask = layer.raster?.mask
    if (layerMask?.enabled && layerMask.density > 0) {
      const shape = artwork(layer, attrs, dashBudget)
      const brush = drag?.brush
      if (brush?.canvas && brush.layer.id === layer.id && brush.layerMask && (!brush.layerMask.feather || brush.featherPreviewVisible)) return shape
      const {x, y, width, height} = layer
      const id = 'studio-layer-mask-' + defs.childElementCount
      const box = {x, y, width, height}
      const definition = svgEl('mask', {id, ...box, maskUnits: 'userSpaceOnUse',
        maskContentUnits: 'userSpaceOnUse', 'mask-type': 'alpha'})
      if (layerMask.density < 1) definition.append(svgEl('rect', {...box, fill: 'white', opacity: 1 - layerMask.density}))
      const asset = pngAssetPath(photoMaskPreviewAsset(layerMask))
      if (asset) definition.append(svgEl('image', {...box, href: asset, preserveAspectRatio: 'none'}))
      defs.append(definition)
      shape.setAttribute('mask', `url(#${id})`)
      return shape
    }
    const gradient = layer.gradient
    if (!gradient) return artwork(layer, attrs, dashBudget)
    const id = 'studio-fill-' + defs.childElementCount
    const options = {id}
    for (const [key,, fallback] of gradientGeometry[gradient.kind]) options[key] = gradientValue(gradient, key, fallback)
    if (gradient.units) options.gradientUnits = gradient.units
    if (gradient.spread) options.spreadMethod = gradient.spread
    if (gradient.transform) options.gradientTransform = svgMatrix(gradient.transform)
    const definition = svgEl(gradient.kind === 'linear' ? 'linearGradient' : 'radialGradient', options)
    for (const stop of gradient.stops) {
      definition.append(svgEl('stop', {offset: stop.offset, 'stop-color': stop.color, 'stop-opacity': stop.opacity ?? 1}))
    }
    defs.append(definition)
    return artwork(layer, {...attrs, fill: `url(#${id})`}, dashBudget)
  }
  const composite = (element, node, group = false) => {
    const blend = node.blend ?? (group ? 'pass-through' : 'normal')
    element.style.mixBlendMode = blendNames.has(blend) && blend !== 'pass-through' && blend !== 'normal' ? blend : ''
    if (group && blend !== 'pass-through') element.style.isolation = 'isolate'
    return element
  }
  const render = id => {
    const group = groups.get(id)
    if (!group) {
      const layer = layerAtFrame(id)
      if (!layer.visible || layer.typography?.empty) return null
      const shape = filled(layer)
      targets.set(id, shape)
      return composite(place(shape, transformFor(layer)), layer)
    }
    const mask = group.clip && layerAtFrame(group.clip)
    if (mask?.videoInactive || mask?.videoCollapsed || mask?.typography?.empty) return null
    const groupTransform = transformFor(group)
    const container = svgEl('g', groupTransform ? {transform: svgMatrix(groupTransform)} : {})
    container.dataset.group = id
    if (group.visible === false) {
      container.setAttribute('display', 'none')
      return container
    }
    if (group.opacity != null && group.opacity !== 1) container.setAttribute('opacity', group.opacity)
    composite(container, group, true)
    targets.set(id, container)
    const body = svgEl('g', {})
    for (const child of group.members) {
      if (child === group.clip) continue
      const item = render(child)
      if (item) body.append(item)
    }
    if (mask) {
      const clipId = `studio-clip-${defs.childElementCount}`
      const clip = svgEl('clipPath', {id: clipId, clipPathUnits: 'userSpaceOnUse'})
      const shape = artwork(mask, {fill: '#000', opacity: 1, stroke: 'none', 'clip-rule': mask.fill_rule || 'nonzero'})
      shape.removeAttribute('data-layer')
      const maskTransform = transformFor(mask)
      clip.append(place(shape, maskTransform))
      defs.append(clip)
      const paintedMask = mask.visible && mask.opacity !== 0 && (mask.fill !== 'none' || mask.stroke && mask.stroke !== 'none')
      const clippedContent = paintedMask ? body : container
      clippedContent.setAttribute('clip-path', `url(#${clipId})`)
      targets.set(mask.id, shape)
      if (paintedMask && mask.fill !== 'none') {
        container.append(composite(place(filled(mask, {stroke: 'none'}), maskTransform), mask))
      }
      container.append(body)
      if (paintedMask && mask.stroke && mask.stroke !== 'none') {
        const outline = artwork(mask, {fill: 'none'}, dashBudget)
        if (mask.fill !== 'none') {
          outline.removeAttribute('data-layer')
          outline.dataset.maskStroke = mask.id
        }
        container.append(composite(place(outline, maskTransform), mask))
      }
    } else container.append(body)
    return container
  }
  const nodes = roots.map(render).filter(Boolean)
  if (defs.childElementCount) nodes.unshift(defs)
  if (drag?.creating && draft) nodes.push(artwork(draft))
  art.replaceChildren(...nodes)
  return targets
}

function transformedBounds(node, matrix) {
  const {x, y, width, height} = node.getBBox()
  const points = [[x, y], [x + width, y], [x, y + height], [x + width, y + height]]
    .map(([x, y]) => matrix.transformPoint({x, y}))
  const xs = points.map(point => point.x), ys = points.map(point => point.y)
  return [Math.min(...xs), Math.min(...ys), Math.max(...xs) - Math.min(...xs), Math.max(...ys) - Math.min(...ys)]
}

function geometryBounds(layer, node, art, world = activeWorldMatrix(layer.id)) {
  if (layer.kind === 'ellipse') {
    const rx = layer.width / 2, ry = layer.height / 2
    const center = world.transformPoint({x: layer.x + rx, y: layer.y + ry})
    const xRadius = Math.hypot(world.a * rx, world.c * ry)
    const yRadius = Math.hypot(world.b * rx, world.d * ry)
    return [center.x - xRadius, center.y - yRadius, 2 * xRadius, 2 * yRadius]
  }
  if (layer.kind === 'path') {
    const matrix = world.translate(layer.x, layer.y).scale(...pathScale(layer))
    if (!layer.typography && (matrix.b !== 0 || matrix.c !== 0)) {
      // Transform the path itself before measuring so rotating its bounds cannot inflate them.
      const d = segmentsOf(layer.d).map(({command, points}) => command + points.map(([x, y]) => {
        const point = matrix.transformPoint({x, y})
        return ` ${point.x} ${point.y}`
      }).join('')).join(' ')
      const path = svgEl('path', {d, visibility: 'hidden', 'pointer-events': 'none'})
      art.append(path)
      const {x, y, width, height} = path.getBBox()
      path.remove()
      return [x, y, width, height]
    }
    return transformedBounds(node, matrix)
  }
  return transformedBounds(node, world)
}

function selectionBounds(id, targets, art) {
  const target = targets.get(id)
  if (!target) return null
  const group = groups.get(id)
  if (!group) return geometryBounds(layers.get(id), target, art)
  if (group.frame) return transformedBounds({getBBox:()=>group.frame}, activeWorldMatrix(id))
  if (group.clip) return geometryBounds(layers.get(group.clip), targets.get(group.clip), art)
  let union = null
  for (const member of group.members) {
    const bounds = selectionBounds(member, targets, art)
    if (!bounds) continue
    if (!union) { union = bounds; continue }
    const [x, y, width, height] = bounds
    const left = Math.min(union[0], x), top = Math.min(union[1], y)
    union = [left, top, Math.max(union[0] + union[2], x + width) - left,
      Math.max(union[1] + union[3], y + height) - top]
  }
  return union
}

const pathTokens = /[MLQCZ]|[+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?/g
const pathArity = {M: 1, L: 1, Q: 2, C: 3, Z: 0}
let parsedPath, parsedSegments

function segmentsOf(d) {
  if (d === parsedPath) return parsedSegments
  const tokens = d.match(pathTokens)
  const segments = []
  for (let i = 0; i < tokens.length;) {
    const command = tokens[i++]
    const points = []
    for (let j = 0; j < pathArity[command]; j++) points.push([Number(tokens[i++]), Number(tokens[i++])])
    segments.push({command, points})
  }
  parsedPath = d
  parsedSegments = segments
  return segments
}

const roundCoordinate = value => Number(value.toFixed(3))
function pathString(segments, offsetX = 0, offsetY = 0) {
  return segments.map(({command, points}) =>
    [command, ...points.flatMap(([x, y]) => [roundCoordinate(x - offsetX), roundCoordinate(y - offsetY)])].join(' ')
  ).join(' ')
}

function penSegments(anchors) {
  return anchors.map((anchor, index) => {
    const point = [anchor.x, anchor.y]
    if (index === 0) return {command: 'M', points: [point]}
    const previous = anchors[index - 1]
    if (!previous.tangent && !anchor.tangent) return {command: 'L', points: [point]}
    const defaultTangent = [(anchor.x - previous.x) / 3, (anchor.y - previous.y) / 3]
    const [outX, outY] = previous.tangent || defaultTangent
    const [inX, inY] = anchor.tangent || defaultTangent
    return {command: 'C', points: [[previous.x + outX, previous.y + outY], [anchor.x - inX, anchor.y - inY], point]}
  })
}

function pathScale(layer) {
  return [layer.width / layer.view_width, layer.height / layer.view_height]
}

function pathNodes(segments, map, unit, active, editable) {
  const lines = [], controls = [], anchors = []
  let previous, start
  for (const [segment, {command, points}] of segments.entries()) {
    const canvas = points.map(map)
    const anchor = canvas.at(-1)
    if (command === 'M') start = anchor
    if (command === 'Z') { previous = start; continue }
    canvas.forEach(([x, y], point) => {
      const control = point !== canvas.length - 1
      if (control) {
        const [ax, ay] = command === 'C' && point === 0 ? previous || anchor : anchor
        lines.push(svgEl('line', {x1: ax, y1: ay, x2: x, y2: y, class: 'path-tangent'}))
        if (command === 'Q' && previous) {
          lines.push(svgEl('line', {x1: previous[0], y1: previous[1], x2: x, y2: y, class: 'path-tangent'}))
        }
      }
      const picked = editable && active?.segment === segment && active?.point === point
      const klass = `path-marker ${control ? 'control' : 'anchor'}${picked ? ' picked' : ''}`
      const radius = unit * (control ? 3 : 3.5)
      const shape = control ? svgEl('circle', {cx: x, cy: y, r: radius, class: klass})
        : svgEl('rect', {x: x - radius, y: y - radius, width: radius * 2, height: radius * 2, class: klass})
      const hit = editable ? svgEl('circle', {cx: x, cy: y, r: unit * 7, class: 'point-hit',
        'data-segment': segment, 'data-point': point}) : null
      const group = hit ? svgEl('g', {}) : shape
      if (hit) group.append(shape, hit)
      const markers = control ? controls : anchors
      markers.push(group)
    })
    previous = anchor
  }
  return [...lines, ...controls, ...anchors]
}

function drawTypeBaselineGuide() {
  const overlay = $('#type-baseline-overlay')
  overlay.replaceChildren()
  const layer = supportsType() && !grouping && bounds && displayedLayer()
  if (!layer?.visible || !layer.typography?.baseline?.d || tool === 'pen') return
  for (let id = parents.get(layer.id); id; id = parents.get(id)) {
    if (groups.get(id)?.visible === false) return
  }
  const {d, start, end} = layer.typography.baseline
  const x = drag?.id === layer.id ? preview?.x ?? layer.x : layer.x
  const y = drag?.id === layer.id ? preview?.y ?? layer.y : layer.y
  const matrix = activeWorldMatrix(layer.id).translate(x, y).scale(...pathScale(layer))
  const board = activeBoard()
  overlay.setAttribute('viewBox', `${board.x} ${board.y} ${board.width} ${board.height}`)
  const group = svgEl('g', {transform: svgMatrix(matrixValues(matrix)), 'data-type-baseline-guide': ''})
  if (typeGuideCache?.d !== d) {
    typeGuideCache = {d, path: svgEl('path', {d, fill: 'none', 'vector-effect': 'non-scaling-stroke', class: 'type-guide-line'})}
  }
  const {path} = typeGuideCache
  group.append(path)
  overlay.append(group)
  if (typeGuideCache.start !== start || typeGuideCache.end !== end) {
    const length = path.getTotalLength()
    if (!Number.isFinite(length) || length <= 0) return
    Object.assign(typeGuideCache, {start, end, points: [path.getPointAtLength(start * length), path.getPointAtLength(end * length)]})
  }
  const radius = 3.5 * board.width / $('#sheet').getBoundingClientRect().width
  for (const [index, point] of typeGuideCache.points.entries()) {
    const world = matrix.transformPoint(point)
    const name = index ? 'end' : 'start'
    if (![world.x, world.y, radius].every(Number.isFinite)) continue
    overlay.append(svgEl('circle', {cx: world.x, cy: world.y, r: radius, class: 'type-guide-' + name,
      'vector-effect': 'non-scaling-stroke'}))
  }
}

function drawPathOverlay() {
  drawTypeBaselineGuide()
  const overlay = $('#point-overlay'), hints = $('#tool-hint')
  if (mode === 'video' && videoAnchorPoint) {
    const board = activeBoard()
    const unit = board.width / $('#sheet').getBoundingClientRect().width
    if (!Number.isFinite(unit) || !unit) { overlay.replaceChildren(); return }
    const {x, y} = videoAnchorPoint
    const pivot = svgEl('g', {transform: `translate(${x} ${y})`, 'data-video-anchor': '', 'data-x': x, 'data-y': y})
    const size = 7 * unit
    pivot.append(svgEl('circle', {r: 4 * unit}), svgEl('path', {d: `M${-size} 0H${size} M0 ${-size}V${size}`}))
    overlay.setAttribute('viewBox', `${board.x} ${board.y} ${board.width} ${board.height}`)
    overlay.replaceChildren(pivot)
    hints.hidden = true
    return
  }
  if (supportsType() && tool === 'text') {
    overlay.replaceChildren()
    hints.hidden = false
    hints.textContent = 'Click to place text · Enter places text at the artboard center'
    return
  }
  if (mode !== 'draw') {
    overlay.replaceChildren()
    hints.hidden = true
    return
  }
  const selectedLayer = displayedLayer()
  const pointEditing = tool === 'direct' && selectedLayer?.kind === 'path' && !selectedLayer.typography
    && (selectedLayer.visible || groups.get(parents.get(selectedLayer.id))?.clip === selectedLayer.id)
  hints.hidden = tool !== 'pen' && tool !== 'direct'
  if (!hints.hidden) hints.textContent = tool === 'pen'
    ? 'Click to add anchors · Drag to curve · Enter to finish · Esc to cancel'
    : selectedLayer?.typography ? 'Outline the text to edit its vector points'
      : !pointEditing ? 'Select a path to edit anchors and handles'
      : selectedLayer.locked ? 'Unlock this path to edit its points' : 'Drag an anchor or handle'
  if (tool !== 'pen' && !pointEditing) { overlay.replaceChildren(); return }
  const board = activeBoard()
  const unit = board.width / $('#sheet').getBoundingClientRect().width
  overlay.setAttribute('viewBox', `${board.x} ${board.y} ${board.width} ${board.height}`)
  if (tool === 'pen') {
    const anchors = [...(pen?.anchors || []), ...(drag?.penAnchor ? [drag.penAnchor] : [])]
    const segments = penSegments(anchors)
    const outline = svgEl('path', {d: pathString(segments), class: 'path-outline'})
    const nodes = pathNodes(segments, point => point, unit, null, false)
    if (drag?.penAnchor?.tangent) {
      const {x, y, tangent: [dx, dy]} = drag.penAnchor
      nodes.push(svgEl('line', {x1: x - dx, y1: y - dy, x2: x + dx, y2: y + dy, class: 'path-tangent'}),
        svgEl('circle', {cx: x + dx, cy: y + dy, r: unit * 3, class: 'path-marker control'}))
    }
    overlay.replaceChildren(outline, ...nodes)
  } else {
    const layer = selectedLayer
    const [sx, sy] = pathScale(layer)
    const segments = drag?.pointEdit?.preview ?? segmentsOf(layer.d)
    const world = worldMatrices.get(layer.id)
    overlay.replaceChildren(...pathNodes(segments, ([x, y]) => {
      const point = world.transformPoint({x: layer.x + x * sx, y: layer.y + y * sy})
      return [point.x, point.y]
    },
      unit, drag?.pointEdit, !layer.locked))
  }
}

function uniqueLayerId(kind, reserved) {
  let suffix = 1
  let id = kind + '-' + suffix
  while (layers.has(id) || groups.has(id) || reserved?.has(id)) id = kind + '-' + ++suffix
  return id
}

function uniqueVideoSplitId() {
  return uniqueLayerId('split', new Set(audioClips().map(clip => clip.id)))
}

function finishPen(close = false) {
  if (busy || drag || !pen) return
  if (pen.anchors.length < 2) { say('Add at least two anchors'); return }
  const segments = penSegments(pen.anchors)
  if (close) segments.push({command: 'Z', points: []})
  const points = segments.flatMap(segment => segment.points)
  const xs = points.map(([x]) => x), ys = points.map(([, y]) => y)
  const x = roundCoordinate(Math.min(...xs)), y = roundCoordinate(Math.min(...ys))
  const id = uniqueLayerId('path')
  const shape = {op: 'create', kind: 'path', id, x, y,
    width: Math.max(1, roundCoordinate(Math.max(...xs) - x)),
    height: Math.max(1, roundCoordinate(Math.max(...ys) - y)),
    d: pathString(segments, x, y), fill: close ? '#AB86CA' : 'none',
    stroke: '#21183d', stroke_width: 2.5}
  const revision = pen.revision
  const draft = pen
  pen = null
  setTool('direct')
  apply([shape, {op: 'select', id}], revision).then(saved => {
    if (!saved && tool === 'direct') {
      pen = {...draft, revision: doc.revision}
      setTool('pen')
    }
  })
}

function closeTo(anchor, point, unit, pixels) {
  return anchor && Math.hypot(anchor.x - point.x, anchor.y - point.y) <= unit * pixels
}

function view() {
  const sheet = $('#sheet')
  sheet.style.setProperty('--px', pan[0] + 'px')
  sheet.style.setProperty('--py', pan[1] + 'px')
  sheet.style.setProperty('--zoom', zoom)
  $('.pct').textContent = Math.round(zoom * 100) + '%'
  drawPathOverlay()
  showPhotoBrushCursor()
}

function draw() {
  syncOnionPreview()
  if (mode === 'sculpt') { loadSculptGeometry(); return }
  if (mode === 'audio' || mode === 'docs') return
  updatePhotoBrushUI()
  if (supportsType() && tool === 'text') {
    $('#stage').tabIndex = 0
    $('#stage').setAttribute('aria-label', 'Text placement canvas')
    $('#stage').setAttribute('aria-describedby', 'tool-hint')
  }
  const board = activeBoard()
  const {width, height} = board
  const art = $('#art'), sheet = $('#sheet'), box = $('#box')
  sheet.style.aspectRatio = `${width} / ${height}`
  sheet.style.width = `min(100cqw, ${100 * width / height}cqh)`
  art.setAttribute('viewBox', `${board.x} ${board.y} ${width} ${height}`)
  const dimensions = $('#dimensions')
  dimensions.textContent = artboardSizeText(width, height)
  dimensions.title = `${width} × ${height}`
  const item = mode === 'draw' || mode === 'photo' ? displayedLayer() : null
  const pointPath = drag?.pointEdit?.preview
  const layer = drag?.creating ? preview : item && {...item, ...preview,
    ...(pointPath ? {d: pathString(pointPath)} : {})}
  const targets = scene(art, layer)
  if (mode === 'canvas') canvasFrameTargets = {revision:doc.revision,nodes:targets}
  drawCanvasFrame(art)
  if (grouping && supportsArrange()) {
    const outline = svgEl('g', {'pointer-events': 'none', 'aria-hidden': 'true', 'data-arrange-outlines': ''})
    for (const id of groupPicks) {
      const geometry = selectionBounds(id, targets, art)
      if (!geometry?.every(Number.isFinite)) continue
      const [x, y, width, height] = geometry
      outline.append(svgEl('rect', {x, y, width, height, fill: 'none', stroke: '#ab8bff',
        'stroke-width': 1.5, 'stroke-dasharray': '4 3', 'vector-effect': 'non-scaling-stroke'}))
    }
    art.append(outline)
  }
  videoAnchorPoint = null
  const animationLayer = mode === 'video' && videoLayer()
  if (!playback && animationLayer && videoSpanContains(animationLayer, videoFrame) && targets.has(animationLayer.id)) {
    const sample = sampleVideoLayer(animationLayer, currentVideoKeyDraft(), !playback)
    if (videoMotionProperties.some(key => sample[key] !== undefined)) {
      const pivot = worldMatrices.get(animationLayer.id).transformPoint({
        x: sample.x + videoChannelValue(sample, 'anchor_x'), y: sample.y + videoChannelValue(sample, 'anchor_y'),
      })
      if (Number.isFinite(pivot.x) && Number.isFinite(pivot.y)) videoAnchorPoint = pivot
    }
  }
  const mask = layer && groups.get(parents.get(layer.id))?.clip === layer.id
  const target = targets.get(focusedGroup || layer?.id)
  if (mask && target) {
    const outline = artwork(layer, {fill: 'none', stroke: '#ab8bff', opacity: 1,
      'stroke-width': 1.5, 'stroke-dasharray': '4 3', 'vector-effect': 'non-scaling-stroke'})
    outline.removeAttribute('data-layer')
    const reveal = svgEl('g', {transform: svgMatrix(matrixValues(activeWorldMatrix(layer.id))),
      'pointer-events': 'none', 'aria-hidden': 'true', 'data-mask-outline': ''})
    reveal.append(outline)
    art.append(reveal)
  }
  box.hidden = mode === 'canvas' || mode === 'video' || grouping && supportsArrange() || !bounds || (!focusedGroup && !layer?.visible && !mask) || tool === 'pen'
    || tool === 'text' || (tool === 'direct' && layer?.kind === 'path' && !layer.typography) || (!target && !drag?.creating)
  selectionFrame = null
  if (!box.hidden) {
    let geometry = layer ? [layer.x, layer.y, layer.width, layer.height] : [0, 0, 0, 0]
    const world = layer && activeWorldMatrix(layer.id)
    if (focusedGroup) {
      const groupBounds = selectionBounds(focusedGroup, targets, art)
      if (groupBounds) geometry = groupBounds
      else box.hidden = true
    } else if (target && (mask || world && !world.isIdentity || !project.demo && layer?.kind === 'path')) {
      geometry = geometryBounds(layer, target, art)
    }
    const [x, y, boxWidth, boxHeight] = geometry
    if (x + boxWidth < board.x || x > board.x + width || y + boxHeight < board.y || y > board.y + height) box.hidden = true
    Object.assign(box.style, {left: (x - board.x) / width * 100 + '%', top: (y - board.y) / height * 100 + '%',
      width: boxWidth / width * 100 + '%', height: boxHeight / height * 100 + '%'})
    const id = focusedGroup || layer?.id
    const locked = lockedNodes.has(id)
    box.classList.toggle('locked', locked)
    const showHandles = id && !box.hidden && !locked && tool === 'select' && !grouping
      && (!drag || drag.handle) && geometry.every(Number.isFinite)
    box.classList.toggle('handles', Boolean(showHandles))
    box.classList.toggle('resizable', boxWidth > 0 && boxHeight > 0)
    if (showHandles) selectionFrame = {id, x, y, width: boxWidth, height: boxHeight}
    box.querySelector('small').textContent = `${Math.round(boxWidth)} × ${Math.round(boxHeight)}`
  }
  view()
}

const PNG_MAX_SIDE = 16_384
const PNG_MAX_PIXELS = 9_000_000
const pngHex = /^#[0-9a-f]{6}$/i

function imageFilename(extension, board = activeBoard()) {
  const stem = project.filename.replace(/\.svg$/i, '')
  return stem + (doc.artboards ? '-' + board.id : '') + '.' + extension
}
const pngFilename = () => imageFilename('png')

const ANIMATION_MAX_FRAMES = 600
const ANIMATION_MAX_PIXELS = 240_000_000
const GUARDED_IMAGE_MAX_BYTES = 32 * 1024 * 1024
const OTIO_MAX_BYTES = 64 * 1024 * 1024
const SPRITE_ZIP_MAX_BYTES = 34 * 1024 * 1024
const timelinePackageFilename = format => project.filename.replace(/\.svg$/i, '') + '.' + format + '.zip'
const timelinePackageFormats = {
  otio: {label: 'OpenTimelineIO', manifest: 'timeline.otio', audio: 'Sound is packaged as normalized WAV.'},
  fcpxml: {label: 'Final Cut Pro XML', manifest: 'timeline.fcpxml',
    audio: 'Linked sound is embedded in the movies as stereo PCM16. Independent sound is packaged as normalized WAV.'},
}
const GIF_PLAYBACK_FPS = 50
const gifMaxPlays = 65_536
const spriteExport = 'sprite-sheet'
const timedExportLabels = {apng: 'Animated PNG', gif: 'Animated GIF', mov: 'QuickTime', lottie: 'Lottie JSON', [spriteExport]: 'Sprite sheet'}
const apngRangeTouched = {from: false, to: false}
let imageExportController = null

function timedExportOptions(maxPlays) {
  const from = $('#apng-from').valueAsNumber
  const to = $('#apng-to').valueAsNumber
  const loop = $('#apng-loop').valueAsNumber
  const valid = Number.isInteger(from) && Number.isInteger(to) && from >= 0 && to >= from
    && to < doc.timeline.frames
  return {from, to, loop, frames: valid ? to - from + 1 : 0, validLoop: Number.isInteger(loop) && loop >= 0 && loop <= maxPlays}
}

function spriteSheetOptions(count, width, height) {
  const columnsInput = $('#sprite-columns'), paddingInput = $('#sprite-padding')
  const automatic = Math.ceil(Math.sqrt(count))
  const explicit = columnsInput.valueAsNumber
  const padding = paddingInput.valueAsNumber
  const auto = !columnsInput.value && !columnsInput.validity.badInput
  columnsInput.placeholder = automatic ? `Auto (${automatic})` : 'Auto'
  if (!auto && (!Number.isInteger(explicit) || explicit < 1 || explicit > ANIMATION_MAX_FRAMES)) {
    return {problem: 'Enter 1 to 600 columns, or leave Columns blank for Auto.'}
  }
  if (!Number.isInteger(padding) || padding < 0 || padding > PNG_MAX_SIDE) {
    return {problem: 'Enter a whole padding value from 0 to 16,384 px.'}
  }
  if (count === 0) return {problem: ''}
  const columns = Math.min(count, auto ? automatic : explicit)
  const rows = Math.ceil(count / columns)
  return {explicit: auto ? null : explicit, columns, rows, padding,
    width: columns * width + (columns - 1) * padding,
    height: rows * height + (rows - 1) * padding}
}

function jpegSettings() {
  const board = artboards().find(board => board.id === $('#jpeg-board').value) ?? activeBoard()
  const quality = $('#jpeg-quality').valueAsNumber
  const background = $('#jpeg-background').value === 'custom' ? $('#jpeg-hex').value : null
  return {board, quality, background}
}

function movieSettings() {
  const board = artboards().find(board => board.id === $('#mov-board').value) ?? activeBoard()
  const quality = $('#mov-quality').valueAsNumber
  const background = $('#mov-background').value === 'custom' ? $('#mov-hex').value : '#000000'
  return {board, quality, background, audio: $('#mov-audio').value}
}

function syncImageExportBoard(prefix) {
  const boardInput = $('#' + prefix + '-board'), boards = artboards()
  const prior = boardInput.value || activeBoard().id
  if (boardInput.options.length !== boards.length || boards.some((board, index) =>
    boardInput.options[index].value !== board.id || boardInput.options[index].text !== board.name)) {
    boardInput.replaceChildren(...boards.map(board => new Option(board.name, board.id)))
    boardInput.value = boards.some(board => board.id === prior) ? prior : activeBoard().id
  }
  $('#' + prefix + '-board-field').hidden = boards.length === 1
}

function syncImageEncodingControls(output, busy) {
  for (const prefix of ['jpeg', 'mov']) {
    const active = output === prefix
    const custom = $('#' + prefix + '-background').value === 'custom'
    syncImageExportBoard(prefix)
    $('#' + prefix + '-options').hidden = !active
    $('#' + prefix + '-options').disabled = !active || busy
    $('#' + prefix + '-color-field').hidden = !custom
    $('#' + prefix + '-hex').disabled = !custom
  }
  if (output === 'mov') {
    $('#mov-audio').options[0].text = doc.audio ? 'Saved stereo mix' : 'Automatic'
    $('#mov-note').textContent = !doc.audio
      ? 'Motion JPEG · No saved audio · Up to 32 MiB.'
      : $('#mov-audio').value === 'none' ? 'Motion JPEG · No audio track · Up to 32 MiB.'
        : 'Motion JPEG · 16-bit stereo PCM · Up to 32 MiB.'
  }
  const opaque = output === 'jpeg' || output === 'mov'
  $('#png-background-field').hidden = opaque
  $('#png-background').disabled = opaque || busy
  const pngSolid = !opaque && $('#png-background').value === 'solid'
  $('#png-color-field').hidden = !pngSolid
  $('#png-hex').disabled = !pngSolid || busy
}

function updatePngSize() {
  const form = $('#png-form'), busy = form.getAttribute('aria-busy') === 'true'
  const video = mode === 'video' && Boolean(doc.timeline)
  const animation = Boolean(doc.timeline) && (mode === 'draw' || mode === 'video')
  if (mode === 'draw') {
    const opener = $('#png-settings')
    opener.title = animation ? 'Export PNG, JPEG, animation or sprite sheet' : 'Export PNG or JPEG'
    opener.setAttribute('aria-label', animation ? 'Image and animation export settings' : 'Image export settings')
  }
  const format = $('#png-format')
  const imageWorkspace = ['draw', 'canvas', 'photo', 'video'].includes(mode)
  $('#png-heading').textContent = mode === 'video' ? 'Export video' : animation ? 'Export image or animation' : 'Export image'
  $('#png-format-field').hidden = !imageWorkspace
  format.disabled = !imageWorkspace || busy
  for (const option of format.options) {
    if ([spriteExport, 'apng', 'gif', 'lottie'].includes(option.value)) option.hidden = option.disabled = !animation
    else if (Object.hasOwn(timelinePackageFormats, option.value) || Object.hasOwn(timedExportLabels, option.value)) {
      option.hidden = option.disabled = !video
    }
  }
  if (format.selectedOptions[0]?.disabled) format.value = 'still'
  format.options[0].text = animation ? 'Still PNG' : 'PNG'
  format.options[1].text = animation ? 'Still JPEG' : 'JPEG'
  const output = format.value
  const timed = Object.hasOwn(timedExportLabels, output)
  const jpeg = output === 'jpeg', gif = output === 'gif', movie = output === 'mov', sprite = output === spriteExport
  const lottie = output === 'lottie'
  const lottieMode = lottie ? $('#lottie-mode').value : null
  const hasLoop = timed && !movie && !sprite && !lottie
  const label = jpeg ? 'JPEG' : timedExportLabels[output] ?? 'PNG'
  syncImageEncodingControls(output, busy)
  const packageFormat = timelinePackageFormats[output]
  const interchange = Boolean(packageFormat)
  for (const id of ['png-artboard', 'png-scale-field', 'png-size']) $('#' + id).hidden = interchange
  $('#otio-scope').hidden = !interchange
  $('#sprite-options').hidden = !sprite
  $('#sprite-options').disabled = !sprite || busy
  $('#lottie-options').hidden = !lottie
  $('#lottie-options').disabled = !lottie || busy
  if (lottie) {
    $('#lottie-mode-note').textContent = lottieMode === 'frames'
      ? 'Embeds a PNG for each frame. Works with complex artwork and produces larger files with no editable shapes.'
      : 'Keeps compatible shapes, shape tweens, gradients and clipped groups editable. Choose Rendered frames for unsupported artwork.'
  }
  $('#sprite-size').hidden = true
  if (interchange) {
    $('#timeline-package-manifest').textContent = packageFormat.manifest
    $('#timeline-package-audio').textContent = packageFormat.audio
    $('#png-background-field').hidden = $('#png-color-field').hidden = true
    $('#png-background').disabled = $('#png-hex').disabled = true
    $('#apng-options').hidden = $('#apng-options').disabled = true
    $('#png-limit').hidden = true
    const control = $('#png-download')
    control.disabled = busy
    if (!busy) {
      control.dataset.format = output
      control.innerHTML = icon('download') + 'Download ZIP'
    }
    return {output, label: packageFormat.label, interchange}
  }
  const settings = movie ? movieSettings() : jpeg ? jpegSettings() : null
  const board = settings?.board ?? activeBoard(), scale = Number($('#png-scale').value)
  const width = Math.round(board.width * scale), height = Math.round(board.height * scale)
  const pixels = width * height
  const canvasSizeExceeded = width > PNG_MAX_SIDE || height > PNG_MAX_SIDE || pixels > PNG_MAX_PIXELS
  $('#gif-note').hidden = !gif
  const speedNote = $('#gif-speed')
  speedNote.hidden = !gif || doc.timeline.fps <= GIF_PLAYBACK_FPS
  if (!speedNote.hidden) speedNote.textContent = 'GIF plays at 50 fps. Choose Animated PNG to keep the original speed.'
  $('#apng-options').hidden = !timed
  $('#apng-options').disabled = !timed || busy
  $('#apng-loop-field').hidden = $('#apng-loop-hint').hidden = !hasLoop
  $('#apng-loop').disabled = !hasLoop
  $('#sprite-speed').hidden = !sprite || doc.timeline.fps <= GIF_PLAYBACK_FPS
  let options = null
  if (timed) {
    for (const name of ['from', 'to']) {
      const input = $('#apng-' + name)
      input.max = doc.timeline.frames - 1
      if (!apngRangeTouched[name]) input.value = name === 'from' ? 0 : doc.timeline.frames - 1
    }
    const maxPlays = gif ? gifMaxPlays : 2**32 - 1
    $('#apng-loop').max = maxPlays
    $('#apng-loop-hint').textContent = gif
      ? '0 repeats forever. 1 plays once. Up to 32 MiB.'
      : '0 repeats forever. Up to 32 MiB.'
    options = timedExportOptions(maxPlays)
  }
  $('#png-artboard').textContent = video && !timed ? `${board.name} · Frame ${videoFrame}` : board.name
  const count = options?.frames
  $('#png-size').textContent = `${sprite ? 'Cell ' : ''}${width} × ${height} px${count ? ` · ${count} ${count === 1 ? 'frame' : 'frames'}` : ''}`
  const sheet = sprite ? spriteSheetOptions(count, width, height) : null
  const sheetHasSize = sheet?.width != null
  const sheetSizeExceeded = sheetHasSize &&
    (sheet.width > PNG_MAX_SIDE || sheet.height > PNG_MAX_SIDE || sheet.width * sheet.height > PNG_MAX_PIXELS)
  if (sheetHasSize) {
    $('#sprite-size').hidden = false
    $('#sprite-size').replaceChildren(
      document.createTextNode(`Sheet ${sheet.width} × ${sheet.height} px · `),
      Object.assign(document.createElement('span'), {textContent: `${sheet.columns} × ${sheet.rows} grid`}),
    )
  }
  const limit = $('#png-limit')
  const rangesInvalid = timed && !count
  const framesExceeded = timed && count > ANIMATION_MAX_FRAMES
  const pixelsExceeded = timed && count * pixels > ANIMATION_MAX_PIXELS
  const qualityInvalid = settings && (!Number.isInteger(settings.quality) || settings.quality < 1 || settings.quality > 100)
  const opaqueColorInvalid = settings?.background != null && !pngHex.test(settings.background)
  const badSolid = (sprite || lottie) && $('#png-background').value === 'solid' && !pngHex.test($('#png-hex').value)
  let problem = ''
  if (qualityInvalid) problem = 'Enter a whole quality from 1 to 100.'
  else if (opaqueColorInvalid || badSolid) problem = 'Enter a background color in #RRGGBB format.'
  else if (rangesInvalid) problem = `Enter an inclusive range from 0 to ${doc.timeline.frames - 1}.`
  else if (hasLoop && !options.validLoop) problem = `Enter a whole play count from 0 to ${gif ? '65,536' : '4,294,967,295'}.`
  else if (framesExceeded) problem = `${label} supports up to 600 frames. Shorten the range.`
  else if (sheet?.problem) problem = sheet.problem
  else if (sheetSizeExceeded) problem = 'The sheet exceeds 16,384 px per side or 9,000,000 pixels. Use fewer frames, less padding or a smaller scale.'
  else if (canvasSizeExceeded) problem = 'Use a smaller scale or artboard. Limits are 16,384 px per side and 9,000,000 pixels per frame.'
  else if (pixelsExceeded) problem = `${label} supports up to 240 million pixels across frames. Shorten the range or lower the scale.`
  limit.textContent = problem
  limit.hidden = !problem
  const control = $('#png-download')
  control.disabled = Boolean(problem) || busy
  if (!busy && control.dataset.format !== output) {
    control.dataset.format = output
    control.innerHTML = icon('download') + 'Download ' + (sprite ? 'ZIP' : lottie ? 'JSON' : movie ? 'MOV' : gif ? 'GIF' : timed ? 'APNG' : label)
  }
  return problem ? null : {output, label, timed, options, encoding: settings, board, sheet, lottieMode}
}

async function validImageExport(blob, output) {
  if (output === 'lottie') {
    if (blob.type.split(';')[0] !== 'application/json') return false
    try {
      const animation = JSON.parse(await blob.text())
      return typeof animation?.v === 'string' && Number.isFinite(animation.fr) && animation.fr > 0
        && animation.ip === 0 && Number.isFinite(animation.op) && animation.op > 0
        && Number.isInteger(animation.w) && animation.w > 0 && Number.isInteger(animation.h) && animation.h > 0
        && Array.isArray(animation.layers) && (animation.assets === undefined || Array.isArray(animation.assets))
    } catch {
      return false
    }
  }
  if (output === spriteExport || Object.hasOwn(timelinePackageFormats, output)) {
    if (blob.size < 30 || blob.type.split(';')[0] !== 'application/zip') return false
    const header = new DataView(await blob.slice(0, 4).arrayBuffer())
    return header.getUint32(0) === 0x504b0304
  }
  if (output === 'mov') {
    if (blob.size < 32 || blob.type.split(';')[0] !== 'video/quicktime') return false
    const data = await blob.slice(0, 12).arrayBuffer()
    const decoder = new TextDecoder()
    const typeAndBrand = decoder.decode(data.slice(4))
    let offset = new DataView(data).getUint32(0)
    if (offset < 16 || offset > blob.size || typeAndBrand !== 'ftypqt  ') return false
    let media = false, movie = false
    for (let atoms = 0; offset + 8 <= blob.size && atoms < 16; atoms++) {
      const header = await blob.slice(offset, offset + 8).arrayBuffer()
      const size = new DataView(header).getUint32(0)
      if (size < 8 || offset + size > blob.size) return false
      const kind = decoder.decode(header.slice(4))
      media ||= kind === 'mdat' && size > 8
      movie ||= kind === 'moov' && size > 8
      offset += size
    }
    return media && movie && offset === blob.size
  }
  if (output === 'gif') {
    if (blob.size < 14 || blob.type.split(';')[0] !== 'image/gif') return false
    const prefix = await blob.slice(0, 6).text()
    const trailer = new Uint8Array(await blob.slice(-1).arrayBuffer())[0]
    return (prefix === 'GIF87a' || prefix === 'GIF89a') && trailer === 0x3b
  }
  if (output === 'jpeg') {
    if (blob.size < 4 || blob.type.split(';')[0] !== 'image/jpeg') return false
    const head = new DataView(await blob.slice(0, 2).arrayBuffer())
    const tail = new DataView(await blob.slice(-2).arrayBuffer())
    return head.getUint16(0) === 0xffd8 && tail.getUint16(0) === 0xffd9
  }
  const animation = output === 'apng'
  const mime = animation ? 'image/apng' : 'image/png'
  if (blob.size < 45 || blob.type.split(';')[0] !== mime) return false
  const data = await blob.slice(0, animation ? 65_536 : 8).arrayBuffer()
  const bytes = new Uint8Array(data)
  if (![137, 80, 78, 71, 13, 10, 26, 10].every((value, index) => bytes[index] === value)) return false
  if (!animation) return true
  // An APNG declares animation control before the first image data chunk.
  const chunks = new DataView(data)
  for (let offset = 8; offset + 12 <= bytes.length;) {
    const length = chunks.getUint32(offset)
    const kind = String.fromCharCode(...bytes.subarray(offset + 4, offset + 8))
    if (kind === 'IDAT') return false
    if (kind === 'acTL') return length === 8 && offset + 20 <= bytes.length && chunks.getUint32(offset + 8) > 0
    offset += length + 12
  }
  return false
}

function setupPngExport() {
  const popover = $('#png-export'), form = $('#png-form')
  const hex = $('#png-hex'), picker = $('#png-picker'), background = $('#png-background')
  const error = $('#png-error'), status = $('#png-status')
  const clearError = () => { error.hidden = status.hidden = true }
  popover.addEventListener('beforetoggle', event => {
    if (event.newState === 'open' && doc) {
      if (mode === 'video') stopVideo()
      for (const prefix of ['jpeg', 'mov']) $('#' + prefix + '-board').value = activeBoard().id
      updatePngSize()
    } else if (event.newState === 'closed') imageExportController?.abort()
  })
  $('#png-format').addEventListener('change', () => { clearError(); updatePngSize() })
  for (const name of ['from', 'to', 'loop']) {
    $('#apng-' + name).addEventListener('input', () => {
      if (name !== 'loop') apngRangeTouched[name] = true
      clearError()
      updatePngSize()
    })
  }
  for (const id of ['sprite-columns', 'sprite-padding']) {
    $('#' + id).addEventListener('input', () => { clearError(); updatePngSize() })
  }
  $('#lottie-mode').addEventListener('change', () => { clearError(); updatePngSize() })
  $('#apng-cancel').addEventListener('click', () => imageExportController?.abort())
  $('#png-scale').addEventListener('change', () => { clearError(); updatePngSize() })
  background.addEventListener('change', () => { clearError(); updatePngSize() })
  for (const prefix of ['jpeg', 'mov']) {
    const opaquePicker = $('#' + prefix + '-picker'), opaqueHex = $('#' + prefix + '-hex')
    for (const field of ['board', 'background', 'quality', 'hex', 'picker', ...(prefix === 'mov' ? ['audio'] : [])]) {
      $('#' + prefix + '-' + field).addEventListener('input', () => {
        if (field === 'picker') opaqueHex.value = opaquePicker.value.toUpperCase()
        else if (field === 'hex' && pngHex.test(opaqueHex.value)) opaquePicker.value = opaqueHex.value
        clearError()
        updatePngSize()
      })
    }
  }
  picker.addEventListener('input', () => {
    clearError()
    hex.value = picker.value.toUpperCase()
    if ([spriteExport, 'lottie'].includes($('#png-format').value)) updatePngSize()
  })
  hex.addEventListener('input', () => {
    clearError()
    if (pngHex.test(hex.value)) picker.value = hex.value
    if ([spriteExport, 'lottie'].includes($('#png-format').value)) updatePngSize()
  })
  form.addEventListener('submit', downloadPng)
}

async function downloadPng(event) {
  event.preventDefault()
  const form = event.currentTarget, popover = $('#png-export')
  if (form.getAttribute('aria-busy') === 'true') return
  const settings = updatePngSize()
  if (!settings) return
  const {output, label, timed, options, encoding, board, interchange, sheet, lottieMode} = settings
  const movie = output === 'mov'
  const controller = timed || encoding || interchange ? new AbortController() : null
  const cancel = $('#apng-cancel'), status = $('#png-status')
  const error = $('#png-error'), control = $('#png-download')
  const extension = sheet ? 'sprite-sheet.zip' : lottieMode ? 'lottie.json' : movie ? 'mov' : output === 'jpeg' ? 'jpg' : output === 'gif' ? 'gif' : 'png'
  const filename = interchange ? timelinePackageFilename(output) : imageFilename(extension, board)
  const params = new URLSearchParams()
  if (controller) params.set('revision', String(doc.revision))
  if (!interchange) {
    const solid = !encoding && $('#png-background').value === 'solid'
    const hex = $('#png-hex').value
    if (solid && !pngHex.test(hex)) return
    params.set('scale', $('#png-scale').value)
    if (doc.artboards) params.set('board', board.id)
    if (encoding) {
      params.set('quality', String(encoding.quality))
      if (encoding.background) params.set('background', encoding.background)
    }
    if (timed) {
      params.set('from', String(options.from))
      params.set('to', String(options.to))
      if (movie) params.set('audio', encoding.audio)
      else if (sheet) {
        if (sheet.explicit != null) params.set('columns', String(sheet.explicit))
        if (sheet.padding) params.set('padding', String(sheet.padding))
      } else if (lottieMode) params.set('lottie_mode', lottieMode)
      else params.set('loop', String(options.loop))
    } else if (mode === 'video' && doc.timeline) params.set('frame', String(videoFrame))
    if (solid) params.set('background', hex)
  }
  const disabled = new Map()
  error.hidden = status.hidden = true
  form.setAttribute('aria-busy', 'true')
  control.disabled = true
  control.textContent = interchange ? 'Packaging timeline…' : sheet ? 'Rendering sprite sheet…' : lottieMode ? 'Exporting Lottie…' : movie ? 'Rendering movie…' : timed ? 'Rendering animation…' : 'Rendering…'
  imageExportController = controller
  cancel.hidden = !controller
  if (controller) {
    for (const id of ['png-scale', 'png-picker']) {
      const input = $('#' + id)
      disabled.set(input, input.disabled)
      input.disabled = true
    }
    updatePngSize()
    cancel.focus()
  }
  try {
    const endpoint = '/export.' + (interchange ? output + '.zip' : timed && !sheet && !lottieMode ? output : extension) + '?'
    const response = await fetch(projectPrefix + endpoint + params, controller ? {signal: controller.signal} : undefined)
    if (!response.ok) {
      const problem = await response.json().catch(() => null)
      const message = problem?.error || `${label} export failed (HTTP ${response.status})`
      const guidance = lottieMode === 'vector' && response.status === 422
        ? message.replace(/\s*[;.]\s*(?:use|choose) (?:frames mode|--lottie-mode frames)[.!]?\s*$/i,
          '. Choose Rendered frames to export this artwork.')
        : message
      throw new Error(guidance)
    }
    const maxBytes = interchange ? OTIO_MAX_BYTES : sheet ? SPRITE_ZIP_MAX_BYTES : GUARDED_IMAGE_MAX_BYTES
    const encodedTooLarge = interchange ? `The ${label} package exceeds 64 MiB.`
      : sheet ? 'The sprite sheet ZIP exceeds 34 MiB. Use fewer frames or a smaller scale.' : `${label} exceeds 32 MiB. ${movie ? 'Shorten the range or lower the scale or quality.'
      : encoding ? 'Lower the scale or quality.' : 'Shorten the range or lower the scale.'}`
    if (controller && Number(response.headers.get('Content-Length')) > maxBytes) throw new Error(encodedTooLarge)
    const blob = await response.blob()
    if (controller && blob.size > maxBytes) throw new Error(encodedTooLarge)
    if (!await validImageExport(blob, output)) {
      throw new Error(`Studio did not receive a valid ${label} file`)
    }
    controller?.signal.throwIfAborted()
    imageExportController = null
    const url = URL.createObjectURL(blob)
    const download = document.createElement('a')
    download.href = url
    download.download = filename
    document.body.append(download)
    download.click()
    download.remove()
    setTimeout(() => URL.revokeObjectURL(url), 60_000)
    if (popover.matches(':popover-open')) {
      popover.hidePopover()
      $(mode === 'video' ? '#video-export' : '#png-settings').focus()
    }
  } catch (failure) {
    if (controller?.signal.aborted) {
      if (popover.matches(':popover-open')) {
        status.textContent = interchange ? 'Timeline export canceled.' : sheet ? 'Sprite sheet export canceled.' : lottieMode ? 'Lottie export canceled.' : movie ? 'Movie export canceled.' : timed ? 'Animation export canceled.' : 'JPEG export canceled.'
        status.hidden = false
      }
    } else {
      error.textContent = failure.message || `${label} export failed`
      error.hidden = false
      if (!popover.matches(':popover-open')) say(error.textContent)
    }
  } finally {
    imageExportController = null
    cancel.hidden = true
    form.removeAttribute('aria-busy')
    for (const [input, wasDisabled] of disabled) input.disabled = wasDisabled
    delete control.dataset.format
    updatePngSize()
    if (controller && popover.matches(':popover-open') && !control.disabled) control.focus()
  }
}

async function jsonReply(response) {
  const data = await response.json()
  if (!response.ok) throw new Error(data.error || 'Studio request failed')
  return data
}

async function request(url, options) {
  return jsonReply(await fetch(url, options))
}

async function readState(tag = null) {
  const response = await fetch(projectPrefix + '/state', {
    cache: 'no-store',
    ...(tag ? {headers: {'If-None-Match': tag}} : {}),
  })
  if (tag && response.status === 304) return null
  return {next: await jsonReply(response), tag: response.headers.get('ETag')}
}

function acceptState(snapshot) {
  if (doc && snapshot.next.revision < doc.revision) return
  update(snapshot.next)
  stateTag = snapshot.tag
}

async function reloadState() {
  // A mutation's unconditional read supersedes any earlier poll.
  stateReadEpoch++
  acceptState(await readState())
}

function openNewProject() {
  const dialog = $('#new-project')
  $('#project-menu').hidePopover()
  const form = dialog.querySelector('form')
  form.reset()
  const photo = mode === 'photo'
  form.elements.name.value = photo ? 'Untitled photo' : 'Untitled drawing'
  $('#photo-project-background').disabled = $('#photo-project-background').hidden = !photo
  syncPhotoBackground(form)
  $('#new-project-error').hidden = true
  dialog.showModal()
  $('#project-title').select()
}

const newProject = $('#new-project')
const projectForm = newProject.querySelector('form')
const preset = $('#project-preset')
projectForm.elements.background.addEventListener('change', () => syncPhotoBackground(projectForm))
preset.addEventListener('change', () => {
  if (preset.value === 'custom') return
  const [width, height] = preset.value.split('x')
  projectForm.elements.width.value = width
  projectForm.elements.height.value = height
})
for (const name of ['width', 'height']) {
  projectForm.elements[name].addEventListener('input', () => { preset.value = 'custom' })
}
$('#cancel-new-project').addEventListener('click', () => newProject.close())
newProject.addEventListener('close', () => $('.project-name')?.focus())
newProject.addEventListener('cancel', event => {
  if (projectForm.getAttribute('aria-busy') === 'true') event.preventDefault()
})
projectForm.addEventListener('submit', async event => {
  event.preventDefault()
  if (projectForm.getAttribute('aria-busy') === 'true') return
  const error = $('#new-project-error'), fields = projectForm.elements
  const name = fields.name.value.trim()
  if (!name) {
    error.textContent = 'Enter a project name.'
    error.hidden = false
    fields.name.focus()
    return
  }

  const width = fields.width.valueAsNumber, height = fields.height.valueAsNumber
  if (!validArtboardSide(width) || !validArtboardSide(height)) {
    error.textContent = 'Enter dimensions from 1 to 4,294,967,295 px.'
    error.hidden = false
    fields[validArtboardSide(width) ? 'height' : 'width'].focus()
    return
  }

  const photo = mode === 'photo'
  const sizeProblem = photo && photoSizeProblem(width, height)
  if (sizeProblem) {
    error.textContent = sizeProblem
    error.hidden = false
    fields.width.focus()
    return
  }
  const background = photo ? photoBackgroundValue(projectForm) : undefined
  const submit = projectForm.querySelector('[type=submit]')
  const cancel = $('#cancel-new-project')
  error.hidden = true
  projectForm.setAttribute('aria-busy', 'true')
  submit.disabled = cancel.disabled = true
  submit.textContent = 'Creating…'
  try {
    const created = await request('/new', {
      method: 'POST',
      headers: {'Content-Type': 'application/json'},
      body: JSON.stringify({name, width, height, ...(photo ? {background} : {})}),
    })
    location.assign(openProject(created.url))
  } catch (failure) {
    error.textContent = failure.message
    error.hidden = false
  } finally {
    projectForm.removeAttribute('aria-busy')
    submit.disabled = cancel.disabled = false
    submit.textContent = 'Create project'
  }
})

async function loadProjects() {
  const list = $('#project-list')
  if (!list.childElementCount) list.textContent = 'Loading projects…'
  try {
    const projects = await request('/projects')
    list.replaceChildren(...projects.map(item => {
      const link = document.createElement('a')
      link.href = openProject(item.url)
      link.textContent = item.name
      if (item.id === project.id) {
        link.setAttribute('aria-current', 'page')
        link.insertAdjacentHTML('beforeend', icon('check'))
      }
      return link
    }))
  } catch (error) {
    list.textContent = error.message
  }
}

const PNG_IMPORT_MAX_BYTES = 16 * 1024 * 1024
const JPEG_IMPORT_MAX_BYTES = 16 * 1024 * 1024
const ORA_IMPORT_MAX_BYTES = 32 * 1024 * 1024
const ORA_MEDIA = 'image/openraster'
const photoFormats = [
  {key: 'ora', label: 'OpenRaster', ext: /\.ora$/i, type: ORA_MEDIA, limit: ORA_IMPORT_MAX_BYTES, projectOnly: true},
  {key: 'jpeg', label: 'JPEG', ext: /\.jpe?g$/i, type: 'image/jpeg', limit: JPEG_IMPORT_MAX_BYTES},
  {key: 'png', label: 'PNG', ext: /\.png$/i, type: 'image/png', limit: PNG_IMPORT_MAX_BYTES},
]
let photoPlacement, oraDownload

function choosePhotoFile(action) {
  if (busy || importing || drag) return
  const projectMenu = $('#project-menu')
  if (projectMenu.matches(':popover-open')) projectMenu.hidePopover()
  if (action === 'open-png') {
    $('#open-png-file').click()
  } else {
    const board = activeBoard()
    photoPlacement = {id: uniqueLayerId('image'), revision: doc.revision, x: board.x, y: board.y}
    $('#place-png-file').click()
  }
}

function takePhotoFile(input, place) {
  const file = input.files[0]
  input.value = ''
  if (!file) return null
  const format = photoFormats.find(format => format.ext.test(file.name)) ??
    photoFormats.find(format => file.type === format.type)
  if (!format || place && format.projectOnly) {
    say(place ? 'Choose a JPEG or PNG image to place.' : 'Choose a JPEG, PNG or OpenRaster file.')
    return null
  }
  if (!file.size || file.size > format.limit) {
    say(`Choose a nonempty ${format.label} file of at most ${format.limit / (1024 * 1024)} MiB.`)
    return null
  }
  return {file, format}
}

async function importPhoto(event) {
  const picked = takePhotoFile(event.currentTarget, false)
  if (!picked || importing || busy) return
  const {file, format} = picked
  importing = true
  say(`Opening ${format.label}…`)
  try {
    const created = await request('/import-' + format.key, {
      method: 'POST', headers: {'Content-Type': format.type, 'X-Liris-Filename': encodeURIComponent(file.name)}, body: file,
    })
    if (!/^\/projects\/[a-f0-9]{32}\/$/.test(created.url)) throw new Error('Studio did not return a valid project')
    location.assign(created.url + boardHash('photo'))
  } catch (error) {
    say(error.message)
  } finally {
    importing = false
  }
}

async function downloadOra() {
  if (mode !== 'photo' || oraDownload || busy || doc.layers.some(layer => layer.raster?.mask)) return
  const controller = new AbortController(), revision = doc.revision
  oraDownload = controller
  const button = $('#photo-export-ora'), status = $('#photo-ora-status'), alert = $('#photo-ora-error')
  button.disabled = true
  status.textContent = 'Preparing ORA…'
  status.hidden = false
  alert.hidden = true
  try {
    const query = new URLSearchParams({revision})
    const response = await fetch(`${projectPrefix}/export.ora?${query}`, {signal: controller.signal})
    if (!response.ok) await jsonReply(response)
    if (response.headers.get('Content-Type')?.split(';')[0] !== ORA_MEDIA) throw new Error('Studio did not return an OpenRaster file.')
    const blob = await response.blob()
    const signature = new DataView(await blob.slice(0, 4).arrayBuffer())
    if (controller.signal.aborted || mode !== 'photo') return
    if (signature.byteLength < 4 || signature.getUint32(0) !== 0x504b0304) throw new Error('Studio did not return a valid OpenRaster file.')
    saveDownload(blob, project.filename.replace(/\.[^.]+$/, '') + '.ora')
    const menu = $('#photo-export-menu')
    if (menu.matches(':popover-open')) menu.hidePopover()
    $('#png-settings').focus({preventScroll: true})
  } catch (error) {
    if (!controller.signal.aborted) {
      const message = error.message || 'Could not export the saved project as OpenRaster.'
      alert.textContent = message
      alert.hidden = false
      if (!$('#photo-export-menu').matches(':popover-open')) say(message)
    }
  } finally {
    if (oraDownload === controller) oraDownload = null
    status.hidden = true
    button.disabled = doc.layers.some(layer => layer.raster?.mask)
  }
}

async function placePhoto(event) {
  const picked = takePhotoFile(event.currentTarget, true)
  const placement = photoPlacement
  photoPlacement = null
  if (!picked || !placement || importing || busy || drag) return
  const {file, format} = picked
  const params = new URLSearchParams(placement)
  busy = true
  connection('Placing image…')
  try {
    await request(projectPrefix + '/place-' + format.key + '?' + params, {
      method: 'POST', headers: {'Content-Type': format.type}, body: file,
    })
    focusedGroup = null
    grouping = false
    groupPicks.clear()
    pen = null
    if (mode !== 'canvas') {
      tool = 'select'
      syncWorkspace()
    }
  } catch (error) {
    say(error.message)
  }
  try {
    await reloadState()
    connection('Saved locally')
  } catch (error) {
    connection('Disconnected', true)
    say(error.message)
  } finally {
    busy = false
  }
}

async function importSvg(event) {
  const input = event.currentTarget, file = input.files[0]
  input.value = ''
  if (!file || importing) return
  $('#project-menu').hidePopover()
  if (!file.size || file.size > 4 * 1024 * 1024) {
    say('Choose a nonempty SVG file of at most 4 MiB')
    return
  }
  importing = true
  const control = $('#import-svg')
  control.disabled = true
  say('Importing SVG…')
  try {
    const imported = await request('/import', {
      method: 'POST',
      headers: {'Content-Type': 'image/svg+xml', 'X-Liris-Filename': encodeURIComponent(file.name)},
      body: file,
    })
    location.assign(openProject(imported.url))
  } catch (error) {
    say(error.message)
  } finally {
    importing = false
    control.disabled = false
  }
}

function update(next) {
  if (!doc) {
    const initial = fragment()
    mode = initial.mode
    if (mode === 'docs') restoreSheetRoute()
    if (mode === 'audio') restoreAudioView()
    boardId = initial.id
    if (mode === 'canvas') tool = 'hand'
    syncWorkspace()
  }
  if (doc && next.revision !== doc.revision && cancelCanvasFrameResize()) {
    say('The project changed before resizing finished.')
  }
  const prior = doc && activeBoard().id
  if (doc && next.revision !== doc.revision) {
    if (drag?.brush) endPhotoStroke(false)
    stopVideo(false)
    stopAudio(false)
    audioMix = null
  }
  doc = next
  syncPrototypePreview()
  if (midiImport) syncMidiImport()
  if (!doc.sculpt && !sculptDraft) sculptFrameAsset = null
  const meshPlace = $('#project-menu [data-action="sculpt-place"]')
  meshPlace.disabled = Boolean(doc.sculpt)
  audioHead = Math.min(audioHead, audioLength())
  audioClipId = currentAudioClip()?.id
  for (const key of audioDrafts.keys()) {
    if (!audioClips().some(clip => key.startsWith(clip.id + ':'))) audioDrafts.delete(key)
  }
  videoFrame = Math.min(videoFrame, (doc.timeline?.frames || 1) - 1)
  for (const id of boardDrafts.keys()) {
    if (!artboards().some(board => board.id === id)) {
      boardDrafts.delete(id)
      say('An artboard with unsaved edits was removed')
    }
  }
  boardId = activeBoard().id
  if (prior && prior !== boardId) { zoom = 1; pan = [0, 0]; pen = null }
  updateRoute()
  indexScene()
  if (photoMaskTarget && !layers.get(photoMaskTarget)?.raster?.mask) photoMaskTarget = null
  syncPhotoStrokeReview()
  for (const [key, draft] of videoEaseDrafts) {
    const points = videoChannels.get(draft.id)?.[videoProperties.indexOf(draft.property)]
    if (!points?.some(([frame]) => frame === draft.from)) videoEaseDrafts.delete(key)
  }
  for (const [id] of videoPathDrafts) {
    if (!layers.has(id)) {
      videoPathDrafts.delete(id)
      say('A layer with an unapplied motion path was removed')
    }
  }
  for (const id of videoPathSelection.keys()) if (!layers.has(id)) videoPathSelection.delete(id)
  for (const id of videoEaseChannels.keys()) if (!layers.has(id)) videoEaseChannels.delete(id)
  for (const drafts of [videoKeyDrafts, videoShapeDrafts, videoHintDrafts]) {
    for (const [key, draft] of drafts) {
      if (!layers.has(draft.id) || draft.frame >= (doc.timeline?.frames ?? 0)) {
        drafts.delete(key)
        say('A frame with unapplied key edits was removed')
      }
    }
  }
  for (const id of strokePathLengths.keys()) if (!layers.has(id)) strokePathLengths.delete(id)
  for (const id of strokeDrafts.keys()) {
    if (!layers.has(id)) {
      strokeDrafts.delete(id)
      say('A layer with unapplied stroke edits was removed')
    }
  }
  for (const id of gradientDrafts.keys()) {
    if (!layers.has(id)) {
      gradientDrafts.delete(id)
      gradientSelectedStops.delete(id)
      say('A layer with unapplied fill edits was removed')
    }
  }
  for (const id of nodeAppearanceDrafts.keys()) {
    if (!layers.has(id) && !groups.has(id)) {
      nodeAppearanceDrafts.delete(id)
      say('A layer or group with unapplied appearance edits was removed')
    }
  }
  panels()
  draw()
}

function connection(label, offline = false) {
  $('#connection').textContent = label
  $('.chip').classList.toggle('offline', offline)
}

async function edit(action, changes, revision = doc.revision, reportError = say) {
  if (busy || drag?.handle || drag?.brush) return
  busy = true
  connection('Saving…')
  let saved = false
  try {
    await request(projectPrefix + '/' + action, {method: 'POST', headers: {'Content-Type': 'application/json'},
      body: JSON.stringify(changes ? {changes, revision} : {revision})})
    saved = true
  } catch (error) {
    reportError(error.message)
  }
  try {
    await reloadState()
    connection('Saved locally')
  } catch (error) {
    connection('Disconnected', true)
    say(error.message)
  } finally {
    busy = false
    if (mode === 'audio') syncAudioTransport()
    if (mode === 'video') updateVideoTransport()
    if (mode === 'sculpt' && sculptInspectorTab === 'textures') panels()
  }
  return saved
}
const apply = (changes, revision, reportError) => edit('apply', changes, revision, reportError)
const set = (id, key, value) => apply([{op: 'set', id, [key]: value}])

const layerIndex = layer => doc.layers.findIndex(item => item.id === layer?.id)

async function fitBoard(target) {
  if (mode !== 'canvas' || busy || drag || !['artwork', 'selection'].includes(target)) return
  const board = activeBoard()
  if (board.locked || boardDrafts.has(board.id)) return
  const selection = target === 'selection'
  if (selection ? !savedFitSelection() : !hasVisibleArtwork()) return
  const change = {op: 'fit_board', id: board.id}
  if (selection) change.target = '@selection'
  if (await apply([change], doc.revision) && mode === 'canvas' && activeBoard().id === board.id) {
    zoom = 1
    pan = [0, 0]
    draw()
  }
}

async function boardAction(action) {
  if (mode !== 'canvas' || busy || drag) return
  const boards = artboards(), board = activeBoard(), index = boards.findIndex(item => item.id === board.id)
  if (index < 0) return
  if (action === 'review-board') {
    const draft = boardDrafts.get(board.id)
    if (draft) boardDrafts.set(board.id, {...draft, revision: doc.revision})
    panels()
    $('#inspector input[name="name"]:enabled')?.focus({preventScroll: true})
  } else if (action === 'discard-board') {
    boardDrafts.delete(board.id)
    panels()
  } else if (action === 'add-board') {
    let suffix = 2
    while (boards.some(item => item.id === 'board-' + suffix)) suffix++
    const id = 'board-' + suffix
    const {x, y, width, height} = board
    if (await apply([{op: 'add_board', id, name: 'Artboard ' + suffix, x: x + width + 64, y, width, height}])) {
      changeView(mode, id, 'pushState')
      const name = $('#inspector input[name="name"]')
      name?.focus({preventScroll: true})
      name?.select()
    }
  } else if (action === 'lock-board') {
    apply([{op: 'set_board', id: board.id, locked: !board.locked}])
  } else if (!board.locked) {
    if (action === 'remove-board' && boards.length > 1) {
      const neighbor = boards[index + 1] || boards[index - 1]
      if (await apply([{op: 'remove_board', id: board.id}])) changeView(mode, neighbor.id)
    } else if (action === 'earlier-board' && index > 0 || action === 'later-board' && index < boards.length - 1) {
      apply([{op: 'reorder_board', id: board.id, index: index + (action === 'earlier-board' ? -1 : 1)}])
    }
  }
}

function layerChange(action) {
  const layer = displayedLayer()
  if (!layer || layer.locked || parents.has(layer.id) || busy || drag || pen) return false
  const id = layer.id
  if (action === 'duplicate') {
    const newId = uniqueLayerId(id + '-copy')
    apply([{op: 'duplicate', id, new_id: newId}, {op: 'select', id: newId}])
  } else if (action === 'delete') {
    if (linkedAudioForLayer(id)) { say('Unlink audio in Video before deleting this layer.'); return true }
    apply([{op: 'delete', id}])
  } else {
    const index = layerIndex(layer) + (action === 'forward' ? 1 : -1)
    if (index < 0 || index >= doc.layers.length) return false
    apply([{op: 'reorder', id, index}])
  }
  return true
}

function focusLeaf(id) {
  if (busy || drag || pen) return
  focusedGroup = null
  if (mode === 'canvas' && typePanelLayer(layers.get(id))) tab = 'type'
  else if (mode === 'draw' && layers.get(id)?.typography) tab = 'design'
  if (id !== doc.selection) apply([{op: 'select', id}])
  else { panels(); draw() }
}

function focusGroup(id) {
  if (busy || drag || pen || !groups.has(id)) return
  focusedGroup = id
  canvasFrameError = canvasFrameItemError = ''
  tab = mode === 'canvas' ? 'frame' : 'design'
  panels()
  draw()
  $('#inspector #canvas-frame-heading, #inspector .group-inspector h3')?.focus({preventScroll: true})
}

async function createGroup() {
  if (busy || drag || pen || groupingProblem()) return
  const id = uniqueLayerId('group')
  const parent = groups.get(parents.get(groupPicks.values().next().value))
  const members = (parent?.members || roots).filter(member => groupPicks.has(member))
  if (await apply([{op: 'group', id, members}])) {
    grouping = false
    groupPicks.clear()
    focusGroup(id)
  }
}

async function combineShapes(operation, panel) {
  if (mode !== 'draw' || !grouping || busy || drag || pen || !booleanModes.some(([key]) => key === operation)) return
  const {members, problem} = booleanOperands()
  if (problem) { say(problem); return }
  const id = uniqueLayerId('boolean')
  const pending = {op: 'boolean', id, mode: operation, members: members.map(layer => layer.id)}
  booleanError = ''
  const saved = await apply([pending], doc.revision, message => {
    booleanError = message
  })
  if (!saved) { panels(); return }
  booleanError = ''
  grouping = false
  groupPicks.clear()
  focusedGroup = null
  panels()
  draw()
  panel?.querySelector(`[data-action="select:${CSS.escape(id)}"]`)?.focus()
}

function rememberAdjustment(form) {
  const id = form.dataset.rasterAdjust
  if (!adjustmentDraft || adjustmentDraft.id !== id) {
    adjustmentDraft = {id, revision: Number(form.dataset.revision)}
  }
}

function chooseAdjustment(form, kind) {
  adjustmentKind = kind
  rememberAdjustment(form)
  for (const field of form.querySelectorAll('[data-adjustment-field]')) {
    field.hidden = field.dataset.adjustmentField !== kind
    field.querySelector('input').disabled = field.hidden
  }
}

async function applyRasterAdjustment(form, reset) {
  const id = form.dataset.rasterAdjust, layer = displayedLayer()
  if (mode !== 'photo' || busy || drag || layer?.id !== id || layer.kind !== 'raster' || layer.raster.sequence || layer.locked) return
  if (reset && !layer.raster.original) return
  const revision = Number(form.dataset.revision)
  if (revision !== doc.revision) {
    say('Review the latest image before applying an adjustment')
    return
  }
  const kind = reset ? 'reset' : form.elements.kind.value
  const field = Object.hasOwn(adjustmentFields, kind) ? adjustmentFields[kind] : null
  const adjustment = {kind}
  if (field) {
    const input = form.elements[kind]
    const value = input.valueAsNumber
    if (!input.checkValidity() || !Number.isFinite(value)) {
      input.reportValidity()
      return
    }
    adjustment[field.key] = value
  }
  const pending = adjustmentDraft?.id === id ? adjustmentDraft : null
  if (pending) adjustmentDraft = null
  if (!await apply([{op: 'adjust', id, adjustment}], revision)) {
    if (!adjustmentDraft) adjustmentDraft = pending || {id, revision}
    panels()
  }
}

document.addEventListener('paste', event => {
  const form = event.target.closest('[data-node-appearance]')
  if (form && event.target.name === 'name' && nameControlCharacters.test(event.clipboardData?.getData('text') ?? '')) {
    event.preventDefault()
    nodeAppearanceError(form, 'Names cannot contain control characters.')
  }
})

document.addEventListener('input', event => {
  if (updateProjectColorDraft(event.target) || editPrototypeField(event.target) || rememberCanvasFrameItem(event.target) || rememberCanvasFrame(event.target)) return
  if (event.target.id === 'photo-mask-feather-slider') {
    const slider = event.target
    $('#photo-mask-feather').value = slider.value
    slider.setAttribute('aria-valuetext', slider.value + ' pixels')
    return
  }
  if (rememberStrokeInput(event.target) || rememberGradientInput(event.target) || rememberNodeAppearance(event.target)) return
  if (event.target.id === 'docs-text') { writeDocsDraft('text', event.target.value); return }
  if (rememberSculptEdit(event.target)) return
  const input = event.target
  if (rememberAudioEdit(input)) return
  if (rememberVideoLink(input) || rememberVideoSpan(input)) return
  if (rememberVideoPath(input) || rememberVideoHints(input) || rememberVideoShape(input)) return
  if (rememberVideoEase(input) || rememberVideoEdit(input)) {
    if (mode === 'video') updateVideoTransport()
    return
  }
  const adjust = input.closest('[data-raster-adjust]')
  if (adjust && Object.hasOwn(adjustmentFields, input.name)) {
    adjustmentValues[input.name] = input.value
    rememberAdjustment(adjust)
    return
  }
  const form = input.closest('[data-board-form]')
  if (!form || !['name', 'x', 'y', 'width', 'height'].includes(input.name)) return
  const id = form.dataset.boardForm
  const draft = boardDrafts.get(id)
  boardDrafts.set(id, {
    revision: draft?.revision ?? Number(form.dataset.revision),
    fields: {...draft?.fields, [input.name]: input.value},
  })
  form.nextElementSibling.hidden = false
  const fit = form.closest('aside').querySelector('.board-fit')
  fit.querySelector('fieldset').disabled = true
  fit.querySelector('[data-fit-draft]').hidden = false
})

document.addEventListener('submit', async event => {
  const form = event.target
  if (form.hasAttribute('data-stroke-style')) {
    event.preventDefault()
    await applyStrokeStyle(form)
    return
  }
  if (form.hasAttribute('data-gradient-form')) {
    event.preventDefault()
    await applyGradientDraft(form)
    return
  }
  if (form.hasAttribute('data-node-appearance')) {
    event.preventDefault()
    await applyNodeAppearance(form)
    return
  }
  if (form.id === 'sculpt-transform') {
    event.preventDefault()
    await applySculptTransform(form)
    return
  }
  if (form.dataset.audioEdit) {
    event.preventDefault()
    editAudioClip(form)
    return
  }
  if (form.matches('[data-video-span]')) {
    event.preventDefault()
    await editVideoSpan('apply')
    return
  }
  if (form.matches('[data-video-path]')) {
    event.preventDefault()
    saveVideoPath(form)
    return
  }
  if (form.matches('[data-video-hints]')) {
    event.preventDefault()
    submitVideoHint(form)
    return
  }
  if (form.matches('[data-video-shape]')) {
    event.preventDefault()
    await applyVideoShape(form)
    return
  }
  if (form.matches('[data-video-easing]')) {
    event.preventDefault()
    applyVideoEase(form)
    return
  }
  if (form.hasAttribute('data-video-settings') || form.hasAttribute('data-video-key')) {
    event.preventDefault()
    if (form.hasAttribute('data-video-settings')) applyVideoSettings(form)
    else applyVideoKey(form)
    return
  }
  if (form.dataset.rasterAdjust) {
    event.preventDefault()
    applyRasterAdjustment(form, event.submitter?.value === 'reset')
    return
  }
  if (form.dataset.boardForm) {
    event.preventDefault()
    if (busy || mode !== 'canvas') return
    const board = activeBoard()
    if (board.locked || form.dataset.boardForm !== board.id) return
    const draft = boardDrafts.get(board.id)
    if (draft && draft.revision !== doc.revision) {
      say('Review the latest artboard frame before applying your edits')
      return
    }
    const fields = form.elements
    const name = fields.name.value
    if (!name.trim()) { say('Enter an artboard name'); fields.name.focus(); return }
    const changes = {op: 'set_board', id: board.id}
    if (name !== board.name) changes.name = name
    for (const key of ['x', 'y', 'width', 'height']) {
      const value = fields[key].valueAsNumber
      const size = key === 'width' || key === 'height'
      if (size ? !validArtboardSide(value) : !Number.isFinite(value)) {
        say(size ? 'Enter dimensions from 1 to 4,294,967,295 px.' : 'Enter finite artboard coordinates.')
        fields[key].focus()
        return
      }
      if (value !== board[key]) changes[key] = value
    }
    if (Object.keys(changes).length > 2 && !await apply([changes], Number(form.dataset.revision))) return
    if (draft === boardDrafts.get(board.id)) {
      boardDrafts.delete(board.id)
      panels()
    }
    return
  }
  if (form.matches('#project-color-mode-form')) {
    event.preventDefault()
    submitProjectMode()
    return
  }
  if (form.matches('#project-color-form,#project-color-binding')) {
    event.preventDefault()
    applyProjectColor(form)
    return
  }
  if (form.id === 'prototype-form') {
    event.preventDefault()
    applyPrototypeLink(form)
    return
  }
  if (form.id === 'canvas-frame-item-form') {
    event.preventDefault()
    saveCanvasFrameItem(form)
    return
  }
  if (form.id === 'canvas-frame-form') {
    event.preventDefault()
    applyCanvasFrame(form)
    return
  }
  if (form.id === 'photo-mask-add') {
    event.preventDefault()
    const layer = layers.get(form.dataset.layerId)
    if (!canEditPhotoMask(layer) || layer.raster.mask) return
    const revision = Number(form.dataset.revision)
    if (revision !== doc.revision) { say('Review the saved image before adding a mask.'); panels(); return }
    const from = form.elements.from.value
    if (await apply([{op: 'add_mask', id: layer.id, from}], revision) && displayedLayer()?.id === layer.id) {
      selectPhotoMaskTarget('mask')
    }
    return
  }
  const id = form.dataset.transform
  if (!id) return
  event.preventDefault()
  if (busy || drag || pen || lockedNodes.has(id) || !groups.has(id) && !layers.has(id)) return
  const {dx, dy, rotation, sx, sy, ox, oy} = Object.fromEntries(new FormData(event.target))
  const matrix = new DOMMatrix().translate(Number(dx), Number(dy))
    .translate(Number(ox), Number(oy)).rotate(Number(rotation))
    .scale(Number(sx) / 100, Number(sy) / 100).translate(-Number(ox), -Number(oy))
  if (!matrixValues(matrix).every(Number.isFinite) || !Number.isFinite(matrix.inverse().a)) {
    say('Enter finite values and nonzero scales')
    return
  }
  if (!matrix.isIdentity) apply([{op: 'transform', id, matrix: matrixValues(matrix)}])
})

function cliCommands(cli, filePath, shell) {
  const powershell = shell === 'powershell'
  const quote = value => powershell ? `'${value.replaceAll("'", "''")}'` : `'${value.replaceAll("'", "'\"'\"'")}'`
  const commandFor = (workspace, verb, path, ...args) => [powershell ? '&' : '', quote(cli), workspace, verb, quote(path),
    ...args.map(quote)].filter(Boolean).join(' ')
  const command = (verb, ...args) => commandFor(mode, verb, filePath, ...args)
  const board = activeBoard()
  const typeExamples = supportsType() ? [
    command('add-text', uniqueLayerId('text'), '--text', 'Sample text', '--font-file', 'your-font.ttf',
      '--x', String(board.x + 12), '--y', String(board.y + 12), '--if-revision', String(doc.revision)),
  ] : []
  const render = command('render', pngFilename(), ...(doc.artboards ? ['--board', activeBoard().id] : []),
    '--scale', '1', ...(mode === 'video' && doc.timeline ? ['--frame', String(videoFrame)] : []))
  const jpeg = jpegSettings()
  const quality = Number.isInteger(jpeg.quality) && jpeg.quality >= 1 && jpeg.quality <= 100 ? jpeg.quality : 90
  const renderJpeg = command('render', imageFilename('jpg', jpeg.board), '--format', 'jpeg', '--quality', String(quality),
    ...(doc.artboards ? ['--board', jpeg.board.id] : []), '--scale', $('#png-scale').value,
    ...(jpeg.background && pngHex.test(jpeg.background) ? ['--background', jpeg.background] : []),
    ...(mode === 'video' && doc.timeline ? ['--frame', String(videoFrame)] : []))
  const animationExamples = doc.timeline && (mode === 'draw' || mode === 'video') ? [
    command('render', imageFilename('sprite-sheet.zip', board), '--format', spriteExport,
      '--from', '0', '--to', String(Math.min(doc.timeline.frames - 1, 3)),
      ...(doc.artboards ? ['--board', board.id] : [])),
    command('render', imageFilename('lottie.json', board), '--format', 'lottie', '--lottie-mode', $('#lottie-mode').value,
      '--from', '0', '--to', String(Math.min(doc.timeline.frames - 1, 3)),
      ...(doc.artboards ? ['--board', board.id] : [])),
  ] : []
  if (mode === 'sculpt') return [
    commandFor('sculpt', 'import', 'new-mesh.json', 'source.obj'),
    commandFor('sculpt', 'import', 'new-model.json', 'source.glb'),
    command('inspect'),
    ...(doc.sculpt ? [
      command('mesh'),
      command('set-mesh', '--rotate-y', '30', '--if-revision', String(doc.revision)),
      command('export', 'mesh.obj'),
      command('export', 'mesh.glb', '--if-revision', String(doc.revision)),
      ...((() => {
        const {material, tile, texture} = sculptTextureSlot()
        if (tile == null) return []
        const slot = ['--material', material, '--tile', String(tile)]
        return [
          command('set-texture', 'source.png', ...slot, '--if-revision', String(doc.revision)),
          ...(texture ? [command('paint-texture', ...slot, '--points',
            JSON.stringify([[texture.width / 2, texture.height / 2]]), '--size', '20',
            ...(texture.layers?.length?['--layer',texture.layers.at(-1).id]:[]),'--if-revision', String(doc.revision)),
            command('add-texture-layer',...slot,'--layer',nextSculptLayerId(sculptTextureLayers(texture)),'--if-revision',String(doc.revision)),
            command('export-texture-channel','roughness.png',...slot,'--channel','roughness','--if-revision',String(doc.revision)),
            command('fill-texture-channel',...slot,'--layer',sculptTextureLayers(texture).at(-1).id,'--channel','roughness','--value','0.5','--if-revision',String(doc.revision)),
            ...((layer)=>layer.mask?[command('export-texture-mask','mask.png',...slot,'--layer',layer.id,'--if-revision',String(doc.revision))]:
              [command('add-texture-mask',...slot,'--layer',layer.id,'--background','white','--if-revision',String(doc.revision))])(sculptTextureLayers(texture).at(-1))]
            : [command('create-texture', ...slot, '--width', '512', '--height', '512', '--background', 'transparent', '--if-revision', String(doc.revision))]),
          ...(texture ? [command('export-texture', 'texture.png', ...slot),
            command('remove-texture', ...slot, '--if-revision', String(doc.revision))] : []),
        ]
      })()),
      command('render', 'mesh.png', ...Object.entries(sculptPngOptions()).flatMap(([key, value]) => ['--' + key, String(value)])),
    ] : [command('place', 'source.obj', '--if-revision', String(doc.revision)),
      command('place', 'source.glb', '--if-revision', String(doc.revision))]),
  ].join('\n')
  if (mode === 'docs' && docsView === 'sheets') {
    const sheet = currentSheet()
    return [
      commandFor('docs', 'import', 'imported-sheet.json', 'source.csv'),
      command('import-sheet', 'new-sheet', 'source.csv', '--name', 'Imported sheet', '--if-revision', String(doc.revision)),
      commandFor('docs', 'import', 'imported-workbook.json', 'source.xlsx'),
      ...(sheet ? [
        command('read-range', sheet.id, selectedSheetRange()),
        command('format-range', sheet.id, selectedSheetRange(), '--bold', 'true', '--number-format', 'currency',
          '--decimals', '2', '--if-revision', String(doc.revision)),
        command('set-cell', sheet.id, sheetAddress(sheetActive), '--input', '=SUM(B1:B3)', '--if-revision', String(doc.revision)),
        command('export', 'worksheet.csv', '--format', 'csv', '--sheet', sheet.id),
        command('export', 'worksheet.tsv', '--format', 'tsv', '--sheet', sheet.id),
        command('export', 'workbook.xlsx', '--format', 'xlsx'),
      ] : [command('add-sheet', 'sheet-1', '--name', 'Sheet 1', '--if-revision', String(doc.revision))]),
    ].join('\n')
  }
  if (mode==='docs' && docsView==='slides') {
    const revision=['--if-revision',String(doc.revision)], slide=savedSlide()
    return [
      command('slides'),
      command('slides','--visible'),
      commandFor('docs','import','imported-slides.json','source.pptx'),
      command('preview-outline','outline.md','--format','auto',...revision),
      command('import-outline','outline.md','--format','auto',...revision),
      ...(deckSlides().length ? [
        ...(deckSlides().some(item=>!item.hidden)?[command('export-slides','visible-slides.pptx','--visible',...revision)]:[]),
        command('export-slides','full-deck.pptx',...revision),
        command('export-slides','slides.gif','--width','960','--seconds-per-slide','5',...revision),
        command('export-slides','slides.pdf','--layout','slides',...revision),
      ] : []),
      command('add-slide',nextSlideId(),'--title','A new slide',...revision),
      ...(slide?[command('set-slide',slide.id,'--notes','Speaker notes',...revision),
        command('duplicate-slide',slide.id,nextSlideId(),...revision),
        command('render-slide',slide.id,'slide.png','--scale',$('#slide-render-scale').value,
          ...($('#slide-render-transparent').checked?['--transparent']:[]),...revision),
        command('render-slide',slide.id,'slide.jpg','--format','jpeg','--scale',$('#slide-render-scale').value,...revision),
        command('move-slide',slide.id,'0',...revision),
        command('remove-slide',slide.id,...revision)]:[]),
      command('set-slide-theme','midnight',...revision),
    ].join('\n')
  }
  if (mode === 'docs') return [
    commandFor('docs', 'new', 'new-document.json'),
    commandFor('docs', 'import', 'imported-document.json', 'source.txt'),
    commandFor('docs', 'import', 'imported-word-document.json', 'source.docx'),
    command('inspect', ...(paragraphId ? [paragraphId] : [])),
    command('add-paragraph', nextParagraphId(), '--text', 'A new paragraph', '--if-revision', String(doc.revision)),
    command('export', 'document.txt', '--format', 'txt'),
    command('export', 'document.md', '--format', 'md'),
    command('export', 'document.docx', '--format', 'docx'),
    command('import-sheet', 'recipients', 'recipients.csv', '--name', 'Recipients', '--as-text', '--if-revision', String(doc.revision)),
    ...((mergeSheet || workbookSheets()[0]?.id) ? [
      command('preview-merge', '--sheet', mergeSheet || workbookSheets()[0].id, '--record', '1'),
      command('merge', 'letters.docx', '--sheet', mergeSheet || workbookSheets()[0].id),
    ] : []),
  ].join('\n')
  if (mode === 'audio') {
    const clip = currentAudioClip(), revision = String(doc.revision)
    const midpoint = clip && clip.start + Math.floor(clip.length / 2)
    return [
      commandFor('audio', 'import', 'new-audio.json', 'source.wav'),
      commandFor('audio', 'import', 'new-aiff.json', 'source.aiff'),
      commandFor('audio', 'midi-info', 'source.mid', '--split', 'track'),
      commandFor('audio', 'import', 'new-midi.json', 'source.mid', '--split', 'track'),
      command('place-midi', midiPrefixDefault(), 'source.mid', '--start', String(Math.round(beatTicks(audioHead))),
        '--split', 'track', '--if-revision', revision),
      ...(audioView === 'beats' ? [
        command('set-tempo', '--bpm', '120', '--swing', '0.2', '--if-revision', revision),
        command('add-pattern', beatUniqueId('pattern', sequenceState().patterns), '--bars', '1', '--if-revision', revision),
        ...(activeBeatPattern() ? [
          command('add-note', activeBeatPattern().id, beatUniqueId('note', activeBeatPattern().notes),
            '--voice', 'kick', '--start', '0', '--length', '24', '--if-revision', revision),
          command('place-pattern', beatUniqueId('placement', sequenceState().placements), '--pattern', activeBeatPattern().id,
            '--start', '0', '--if-revision', revision),
        ] : []),
      ] : []),
      command('place', nextAudioId(), 'source.wav', '--start', String(audioHead), '--if-revision', revision),
      ...(clip && !clip.locked ? [
        ...(clip.linked_layer ? [commandFor('video', 'unlink', filePath, clip.linked_layer, '--if-revision', revision)]
          : [command('move-clip', clip.id, '--start', String(audioHead), '--if-revision', revision)]),
        command('set-clip', clip.id, '--gain-db', '-6', '--if-revision', revision),
        command('fade-clip', clip.id, '--side', 'in', '--length', String(Math.min(clip.length, Math.round(audioRate() / 20))),
          '--shape', 'linear', '--if-revision', revision),
        ...(clip.length > 1 && !clip.linked_layer ? [command('split-clip', clip.id, nextAudioId(), '--at', String(midpoint),
          '--if-revision', revision)] : []),
      ] : []),
      command('bounce', $('#audio-bounce-format').value === 'aiff' ? 'mix.aiff' : 'mix.wav', '--bit-depth', $('#audio-bounce-depth').value),
      ...(sequenceState().patterns.length ? [
        command('export-midi', 'notes.mid', '--timing', 'written', '--if-revision', revision),
      ] : []),
      ...(audioLength() ? [command('export-stems', 'stems.zip', '--group', 'track', '--if-revision', revision)] : []),
    ].join('\n')
  }
  if (mode === 'video') {
    const layer = videoLayer(), revision = String(doc.revision)
    const importVideo = [
      commandFor('video', 'import', 'imported-video.json', 'source.mov'),
      commandFor('video', 'import', 'imported-stream.json', '-', '--format', 'mov'),
      commandFor('video', 'import', 'imported-timeline.json', 'timeline.otio.zip'),
      commandFor('video', 'import', 'imported-fcpxml.json', 'timeline.fcpxml.zip'),
      commandFor('video', 'import', 'imported-timeline-stream.json', '-', '--format', 'fcpxml'),
    ]
    if (!doc.timeline) return [
      ...importVideo,
      command('set-timeline', '--fps', '24', '--frames', '120', '--if-revision', revision),
      renderJpeg,
    ].join('\n')
    const batchRange = ['--from', '0', '--to', String(Math.min(doc.timeline.frames - 1, 23))]
    const board = doc.artboards ? ['--board', activeBoard().id] : []
    const span = layer && videoLayerSpan(layer)
    const linkedAudio = linkedAudioForLayer(layer?.id)
    const candidate = audioClips().find(clip => !clip.linked_layer && !clip.locked)
    const movie = movieSettings()
    const movieRange = timedExportOptions(0)
    const movieFrames = movieRange.frames && movieRange.frames <= ANIMATION_MAX_FRAMES
      ? ['--from', String(movieRange.from), '--to', String(movieRange.to)] : batchRange
    const movieQuality = Number.isInteger(movie.quality) && movie.quality >= 1 && movie.quality <= 100 ? movie.quality : 90
    return [
      ...importVideo,
      command('onion', 'onion-overlay.png', '--frame', String(videoFrame), '--overlay-only', 'true',
        ...(doc.artboards ? ['--board', activeBoard().id] : [])),
      ...(canVideoShape(layer) ? [command('set-key', layer.id, '--frame', String(videoFrame),
        '--shape', JSON.stringify({kind: 'ellipse', width: layer.width, height: layer.height, fill: videoShapeBase(layer).fill}),
        '--if-revision', revision)] : []),
      ...(layer && doc.timeline.frames > 1 ? [command('set-motion-path', layer.id,
        '--from', '0', '--to', String(Math.min(doc.timeline.frames - 1, 12)), '--d', 'M 20 20 Q 70 0 120 20',
        '--orient', 'true', '--if-revision', revision)] : []),
      command('lanes', '--if-revision', revision),
      command('export-otio', timelinePackageFilename('otio'), '--if-revision', revision),
      command('export-fcpxml', timelinePackageFilename('fcpxml'), '--if-revision', revision),
      ...(layer?.span ? [command('preview-edit', JSON.stringify({op: 'move_span', id: layer.id, start: layer.span.start}),
        '--if-revision', revision)] : []),
      command('place-mov', nextMovieLayerId(), 'source.mov', '--start', String(videoFrame),
        '--from', '0', '--to', '1', '--silent', '--if-revision', revision),
      ...(doc.timeline.frames >= 2 ? [command('place-sequence', uniqueLayerId('sequence'), 'frames', '--start',
        String(Math.min(videoFrame, doc.timeline.frames - 2)), '--x', '0', '--y', '0', '--if-revision', revision)] : []),
      ...(layer?.raster?.sequence ? [command('ripple', layer.id, '--edge', 'out', '--frames', '1',
        '--if-revision', revision)] : []),
      ...(layer?.raster?.sequence ? (linkedAudio
        ? [command('unlink', layer.id, '--if-revision', revision)]
        : [command('link', layer.id, candidate?.id ?? 'soundtrack', '--if-revision', revision)]) : []),
      ...(layer ? [
        command('set-span', layer.id, '--start', String(span.start), '--end', String(span.end), '--if-revision', revision),
        ...(layer.span ? [command('move-span', layer.id, '--start', String(span.start), '--if-revision', revision),
          command('clear-span', layer.id, '--if-revision', revision)] : []),
        ...(span.end - span.start > 1 && !parents.has(layer.id) ? [command('split-layer', layer.id, uniqueVideoSplitId(),
          '--frame', String(span.start + 1), '--if-revision', revision)] : []),
        command('set-key', layer.id, '--frame', String(videoFrame), '--x', String(sampleVideoLayer(layer).x),
        '--if-revision', revision)] : []),
      command('sample', '--frame', String(videoFrame)),
      ...(doc.audio ? [command('bounce', project.filename.replace(/\.(svg|wav)$/i, '') + '-video.wav', ...batchRange, '--bit-depth', $('#video-wav-depth').value)] : []),
      render,
      renderJpeg,
      command('render', pngFilename().replace(/\.png$/i, '-animation.png'), '--format', 'apng', ...batchRange, ...board, '--loop', '0'),
      command('render', pngFilename().replace(/\.png$/i, '-animation.gif'), '--format', 'gif', ...batchRange, ...board, '--loop', '0'),
      command('render', imageFilename('mov', movie.board), '--format', 'mov', ...movieFrames,
        ...(doc.artboards ? ['--board', movie.board.id] : []), '--scale', $('#png-scale').value,
        '--background', pngHex.test(movie.background) ? movie.background : '#000000',
        '--quality', String(movieQuality), '--audio', movie.audio),
      command('render', 'frames', '--format', 'sequence', ...batchRange, ...board),
      ...animationExamples,
    ].join('\n')
  }
  if (mode === 'canvas') {
    const id = activeBoard().id
    return [
      command('boards'),
      ...typeExamples,
      command('fit-board', id, ...(savedFitSelection() ? ['--target', '@selection'] : []), '--if-revision', String(doc.revision)),
      command('preview-colors', 'palette.json', '--if-revision', String(doc.revision)),
      command('import-colors', 'palette.json', '--if-revision', String(doc.revision)),
      ...(projectColors().length ? [
        command('export-colors', 'palette.json', '--collection', colorExportCollection.trim() || 'Project', '--if-revision', String(doc.revision)),
        command('export-colors', 'palette.css', '--collection', colorExportCollection.trim() || 'Project', '--if-revision', String(doc.revision)),
      ] : []),
      command('export-prototype', 'prototype.html', '--start', id, '--if-revision', String(doc.revision)),
      command('export', '-', '--board', id),
      render,
      renderJpeg,
    ].join('\n')
  }
  if (mode === 'photo') {
    const {x, y} = activeBoard()
    return [
      commandFor('photo', 'new', 'new-photo.json', '--width', '1080', '--height', '1080', '--background', 'transparent'),
      commandFor('photo', 'import', 'new-import.json', 'source.jpg'),
      command('add-layer', uniqueLayerId('image'), '--board', activeBoard().id, '--background', 'transparent'),
      commandFor('photo', 'import', 'new-layered-photo.json', 'source.ora'),
      command('place', uniqueLayerId('image'), 'source.jpg', '--x', String(x), '--y', String(y),
        '--if-revision', String(doc.revision)),
      ...(displayedLayer()?.kind === 'raster' ? [
        ...(displayedLayer().raster.mask ? [
          command('paint', displayedLayer().id, '--target', 'mask', '--color', '#000000',
            '--points', '[[32.5,30.5]]', '--if-revision', String(doc.revision)),
          command('set-mask', displayedLayer().id, '--density', '0.75', '--feather', '8.5', '--if-revision', String(doc.revision)),
        ] : displayedLayer().raster.sequence ? [] : [
          command('add-mask', displayedLayer().id, '--from', 'reveal', '--if-revision', String(doc.revision)),
        ]),
        command('clone', displayedLayer().id, '--points', '[[32.5,30.5],[44.5,30.5]]', '--source', '12.5,30.5',
          '--size', '16', '--if-revision', String(doc.revision)),
        command('heal', displayedLayer().id, '--points', '[[32.5,30.5],[44.5,30.5]]', '--source', '12.5,30.5',
          '--size', '18', '--if-revision', String(doc.revision)),
        command('repair', displayedLayer().id, '--points', '[[32.5,30.5]]', '--size', '18',
          '--if-revision', String(doc.revision)),
        command('paint', displayedLayer().id, '--points', '[[10.5,12.5],[24.5,20.5,0.6]]', '--size', '20',
          '--pressure', 'both', '--if-revision', String(doc.revision)),
        command('adjust', displayedLayer().id, '--exposure', '1', '--if-revision', String(doc.revision)),
      ] : []),
      command('export', 'layered-photo.ora'),
      render,
      renderJpeg,
    ].join('\n')
  }
  return [
    command('inspect'),
    command('selection'),
    ...typeExamples,
    ...(project.demo ? [command('select', 'sun')] : []),
    ...(project.demo || doc.selection ? [
      command('set', '@selection', '--fill', '#F6B942'),
      command('undo'),
    ] : [command('export', '-')]),
    render,
    renderJpeg,
    ...animationExamples,
  ].join('\n')
}

async function setup() {
  const guide = $('#guide')
  try {
    const {cli, project: filePath} = await request(projectPrefix + '/setup')
    const defaultShell = /^(?:[A-Za-z]:[\\/]|\\\\)/.test(cli) ? 'powershell' : 'posix'
    guide.innerHTML = `<div class="between"><h2 id="guide-heading">CLI setup</h2>${button('close', 'x', 'Close')}</div>
      ${mode === 'video' && doc.timeline ? '<p>Animation and numbered sequence examples use an inclusive zero-based range. The sequence writes to a new directory.</p>' : ''}
      ${supportsType() ? '<p>Replace <code>your-font.ttf</code> with a static TrueType font you have permission to embed.</p>' : ''}
      ${mode === 'audio' ? '<p>Use a WAV, AIFF or AIFF-C source. Positions use zero-based sample frames. Bounce writes the stereo mix to a new WAV or AIFF file.</p>' : ''}
      ${mode === 'photo' ? '<p>Use your JPEG or PNG filename in place of <code>source.jpg</code>. Import creates a project. Place adds a raster layer at the active artboard origin. JPEG orientation is applied and metadata is omitted. CMYK, YCCK and embedded color profiles are unsupported. Export PNG, JPEG or layered ORA.</p>' : ''}
      ${mode === 'sculpt' ? '<p>Import opens an OBJ in a new project. Place adds one mesh to this project. Export writes a triangulated OBJ to a new file.</p>' : ''}
      <p>${mode === 'canvas' ? 'Canvas and Draw share the same project.' : 'Studio follows selection and saved edits in the same project.'} Use a terminal with access to the paths shown.${['canvas', 'draw', 'photo', 'video'].includes(mode) ? ' Render saves a PNG to a new file.' : ''}</p>
      <label class="guide-shell">Shell <select id="guide-shell">
        <option value="posix">POSIX shell (bash, zsh, or WSL)</option>
        <option value="powershell">PowerShell</option>
      </select></label>
      <pre class="cmd" id="snippet"></pre>
      <div class="between"><button data-action="copy">${icon('copy')}Copy commands</button>
        <a id="studio-notices" href="/licenses" target="_blank" rel="noopener" hidden>Third-party notices ${icon('arrow-up-right')}</a></div>`
    guide.setAttribute('aria-labelledby', 'guide-heading')
    const shell = $('#guide-shell'), snippet = $('#snippet'), notices = $('#studio-notices')
    shell.value = defaultShell
    const setCommands = () => { snippet.textContent = cliCommands(cli, filePath, shell.value) }
    shell.addEventListener('change', setCommands)
    setCommands()
    if (!guide.open) guide.showModal()
    fetch('/licenses').then(response => { notices.hidden = !response.ok }).catch(() => {})
  } catch (error) {
    say(error.message)
  }
}

function setTool(value) {
  if (drag || mode === 'canvas' && !['hand', 'zoom', 'text'].includes(value)
    || mode === 'video' && !['select', 'hand', 'zoom'].includes(value)
    || mode === 'photo' && !['select', 'hand', 'zoom', ...photoBrushTools].includes(value)) return
  if (value !== 'pen') pen = null
  const state = activeRetouchSource()
  if (state && value !== tool) state.sampling = false
  photoBrushCursor = null
  if ($('#brush-options').matches(':popover-open')) $('#brush-options').hidePopover()
  tool = value
  $('#sheet').dataset.tool = tool
  $('.tools').innerHTML = toolbar()
  draw()
}
function changeZoom(factor) {
  zoom = Math.min(4, Math.max(.25, zoom * factor))
  view()
}

document.addEventListener('click', async event => {
  const control = event.target.closest('[data-action]')
  if (!control || !doc) return
  const [action, value] = control.dataset.action.split(':')
  if (action === 'close') $('#guide').close()
  else if (action === 'copy') {
    try {
      await navigator.clipboard.writeText($('#snippet').textContent)
      control.textContent = 'Copied'
    } catch {
      say('Select the commands above to copy them')
    }
  } else if (action === 'guide') setup()
  else if (action === 'workspace') {
    $('#workspaces').hidePopover()
    if (value !== mode) changeView(value, activeBoard().id, 'pushState')
    $('.bar .brand').focus()
  } else if (action === 'select-board') changeView(mode, value, 'pushState')
  else if (action === 'open-shape-hints' && mode === 'draw' && !busy && !drag && videoHintSpan(displayedLayer())) {
    videoHintsOpen = true
    tab = 'design'
    changeView('video', activeBoard().id, 'pushState')
    $('#inspector').classList.add('show')
    $('.video-shape-hints > summary')?.focus()
  }
  else if (action === 'open-motion-path' && mode === 'draw' && doc.timeline && !busy && !drag) {
    videoPathOpen = true
    tab = 'design'
    changeView('video', activeBoard().id, 'pushState')
    $('#inspector').classList.add('show')
    $('.video-path-panel > summary')?.focus()
  }
  else if (action === 'onion-toggle') toggleOnion()
  else if (action === 'onion-layer') editOnionLayer(value, event.altKey)
  else if (action === 'onion-solo') editOnionLayer(videoLayer()?.id, true)
  else if (action === 'onion-retry') { clearOnionPreview(); syncOnionPreview() }
  else if (action === 'video-open-mov') chooseMov()
  else if (action === 'video-open-timeline') chooseTimelineZip(control)
  else if (action === 'open-png' || action === 'place-png') choosePhotoFile(action)
  else if (action === 'type-on-path') openTypeEditor(null, displayedLayer(), control, true)
  else if (action === 'type-edit') {
    const layer = displayedLayer()
    if (layer?.typography) openTypeEditor(null, layer, control)
  }
  else if (action === 'type-outline') openTypeOutline(displayedLayer(), control)
  else if (action === 'type-review') reviewTypeDraft()
  else if (action === 'type-cancel' && !typeWorking) $('#type-editor').close()
  else if (action === 'type-cancel-outline' && !typeWorking) $('#type-outline').close()
  else if (action === 'photo-new-layer') openNewRaster(control)
  else if (action === 'clone-source') toggleRetouchSampling()
  else if (control.id === 'photo-export-svg') $('#photo-export-menu').hidePopover()
  else if (action === 'photo-export-ora') downloadOra()
  else if (action === 'photo-mask-target') selectPhotoMaskTarget(value)
  else if (action === 'photo-mask-resolve') showPhotoMaskDecision(value)
  else if (action === 'photo-export-png' || action === 'photo-export-jpeg') {
    $('#photo-export-menu').hidePopover()
    $('#png-format').value = action === 'photo-export-jpeg' ? 'jpeg' : 'still'
    $('#png-export').showPopover()
  }
  else if (action.startsWith('sculpt-')) sculptAction(action, value)
  else if (action.startsWith('merge-')) mergeAction(action)
  else if (action === 'slides-open-pptx') openSlidesImport(control)
  else if (action === 'docs-view') changeDocsView(value)
  else if (action === 'sheet-attach') openSheetAttachment(value === 'recipients')
  else if (action === 'sheet-attach-cancel' && !sheetAttaching) $('#sheet-attach-dialog').close()
  else if (action === 'sheet-attach-review') reviewSheetAttachment()
  else if (action === 'sheet-open-delimited') openDelimited()
  else if (action.startsWith('sheet-')) sheetAction(action, value)
  else if (action.startsWith('docs-')) docsAction(action, value, control)
  else if (action.startsWith('gradient-')) gradientAction(action, value, control)
  else if (action.startsWith('stroke-')) strokeAction(action, value, control)
  else if (action.startsWith('audio-')) audioAction(action, value, control)
  else if (action.startsWith('video-')) videoAction(action, value, control, event)
  else if (action === 'fit-board') fitBoard(value)
  else if (action === 'review-node-appearance' || action === 'discard-node-appearance') {
    reviewNodeAppearance(control.closest('[data-node-appearance]'), action === 'discard-node-appearance')
  }
  else if (action === 'review-adjust' && adjustmentDraft?.id === value) {
    adjustmentDraft = {id: value, revision: doc.revision}
    panels()
    $('#adjustment-kind')?.focus()
  }
  else if (['add-board', 'lock-board', 'earlier-board', 'later-board', 'remove-board', 'review-board', 'discard-board'].includes(action)) boardAction(action)
  else if (action === 'layer') layerChange(value)
  else if (action === 'group-mode') {
    if (busy) return
    grouping = !grouping
    groupPicks.clear()
    booleanError = ''
    panels()
    draw()
  } else if (action === 'group-pick') {
    if (busy) return
    booleanError = ''
    if (groupPicks.has(value)) groupPicks.delete(value)
    else groupPicks.add(value)
    panels()
    draw()
  } else if (action === 'arrange-open') openArrange(control)
  else if (action === 'arrange-close' && !arrangeWorking) $('#arrange-dialog').close()
  else if (action === 'arrange-review' && !arrangeWorking) {
    arrangeRevision = doc.revision
    $('#arrange-error').hidden = $('#arrange-saved').hidden = true
    syncArrange()
    $('#arrange-apply:not(:disabled), #arrange-operation')?.focus({preventScroll: true})
  } else if (action === 'canvas-frame-create') createCanvasFrame()
  else if (action.startsWith('project-color-')) projectColorAction(action,value,control)
  else if (action === 'prototype-preview') startPrototypePreview(control)
  else if (action === 'prototype-download') downloadPrototypePlayer()
  else if (['prototype-clear','prototype-discard','prototype-review','prototype-discard-missing'].includes(action)) prototypeAuthorAction(action)
  else if (action === 'canvas-frame-resize') showCanvasFrameSizing()
  else if (action === 'canvas-frame-discard-missing') {
    for (const [id] of missingCanvasFrameDrafts()) canvasFrameDrafts.delete(id)
    for (const [key] of missingCanvasFrameItemDrafts()) canvasFrameItemDrafts.delete(key)
    panels()
  }
  else if (action.startsWith('canvas-frame-item-')) canvasFrameItemAction(action)
  else if (['canvas-frame-clear','canvas-frame-discard','canvas-frame-review'].includes(action)) canvasFrameAction(action)
  else if (action === 'group-create') createGroup()
  else if (action === 'boolean') combineShapes(value, control.closest('aside'))
  else if (action === 'collapse-group') {
    if (collapsed.has(value)) collapsed.delete(value)
    else collapsed.add(value)
    panels()
  } else if (action === 'focus-group') focusGroup(value)
  else if (action === 'ungroup' || action === 'unclip') {
    if (!busy && !drag && !pen && !lockedNodes.has(value)) apply([{op: action, id: value}])
  } else if (action === 'reveal-mask') {
    tab = 'design'
    focusLeaf(value)
  }
  else if (action === 'panel') $('#inspector').classList.toggle('show')
  else if (action === 'tab') { tab = value; panels() }
  else if (action === 'undo' || action === 'redo') edit(action)
  else if (action === 'select') focusLeaf(value)
  else if (action === 'locked' || action === 'visible') {
    const layer = doc.layers.find(layer => layer.id === value)
    set(value, action, !layer[action])
  } else if (action === 'fill' && selected()) set(doc.selection, 'fill', value)
  else if (action === 'tool') {
    const focused = document.activeElement === control
    setTool(value)
    if (value === 'text' && supportsType()) $('#stage').focus({preventScroll: true})
    else if (focused) $(`.tools [data-action="tool:${CSS.escape(value)}"]`)?.focus({preventScroll: true})
  }
  else if (action === 'grid' || action === 'bounds') {
    if (action === 'grid') grid = !grid
    else bounds = !bounds
    $('#stage').classList.toggle('grid', grid)
    $('.tools').innerHTML = toolbar()
    draw()
  } else if (action === 'fit') { zoom = 1; pan = [0, 0]; view() }
  else if (action === 'plus' || action === 'minus') changeZoom(action === 'plus' ? 1.2 : 1 / 1.2)
})

document.addEventListener('change', event => {
  if (changeGradientControl(event.target)) return
  if (mode === 'sculpt' && sculptTextureChange(event.target)) return
  if (event.target.id === 'docs-style') { writeDocsDraft('style', event.target.value); return }
  const input = event.target
  if (input.id === 'photo-mask-from') {
    $('#photo-mask-add-help').textContent = input.value === 'alpha'
      ? 'Move existing transparency into the mask and start a new Reset to original baseline.'
      : 'Hide parts of the image with an editable mask.'
    return
  }
  const maskValues = input.closest('.photo-mask-values')
  if (maskValues) {
    const layer = layers.get(maskValues.dataset.layerId)
    const mask = layer?.raster?.mask, revision = Number(maskValues.dataset.revision)
    if (!mask || !canEditPhotoMask(layer)) return
    if (revision !== doc.revision) { say('The mask changed. Review its latest settings.'); panels(); return }
    if (input.id === 'photo-mask-enabled' && input.checked !== mask.enabled) {
      apply([{op: 'set_mask', id: layer.id, enabled: input.checked}], revision)
    } else if (input.id === 'photo-mask-density') {
      if (!input.value || !input.checkValidity()) { say('Enter a mask density from 0% to 100%.'); panels(); return }
      const density = input.valueAsNumber / 100
      if (density !== mask.density) apply([{op: 'set_mask', id: layer.id, density}], revision)
    } else if (input.id === 'photo-mask-feather' || input.id === 'photo-mask-feather-slider') {
      if (!input.value || !input.checkValidity()) { say('Enter a feather radius from 0 to 1000 pixels.'); panels(); return }
      const feather = input.valueAsNumber
      if (feather !== photoMaskFeather(mask)) apply([{op: 'set_mask', id: layer.id, feather}], revision)
    }
    return
  }
  const form = input.closest('[data-raster-adjust]')
  if (form && input.name === 'kind') {
    chooseAdjustment(form, input.value)
    return
  }
  const key = input.dataset.key, layer = doc && displayedLayer()
  const groupId = input.dataset.clip
  if (groupId) {
    const group = groups.get(groupId)
    if (group && !busy && !drag && !pen && !lockedNodes.has(groupId)
      && group.members.includes(input.value) && layers.has(input.value) && layers.get(input.value).kind !== 'raster'
      && input.value !== group.clip) {
      apply([{op: 'clip', id: groupId, mask: input.value}])
    }
    return
  }
  if (!key || !layer || busy) return
  if (key === 'fill_rule') {
    if (input.value !== (layer.fill_rule || 'nonzero')) set(layer.id, key, input.value)
    return
  }
  const isPaint = key === 'fill' || key === 'stroke'
  if (!input.value || !input.checkValidity() || (isPaint && !/^(none|#[0-9a-f]{3}|#[0-9a-f]{6})$/i.test(input.value))) {
    say(isPaint ? 'Use #RGB, #RRGGBB or none' : 'Enter a number in the accepted range')
    panels()
    return
  }
  const value = isPaint ? input.value.toLowerCase() : Number(input.value) / (key === 'opacity' ? 100 : 1)
  if (key === 'x' || key === 'y') {
    apply([{op: 'move', id: layer.id, x: layer.x, y: layer.y, [key]: value}])
  } else set(layer.id, key, value)
})

document.addEventListener('keydown', event => {
  const key = event.key.toLowerCase()
  if (drag?.brush) {
    if (key === 'escape') { event.preventDefault(); endPhotoStroke(false) }
    return
  }
  if (drag?.handle) {
    if (key === 'escape') {
      event.preventDefault()
      endHandle(false)
    } else if (key === 'shift' || key === 'alt') updateHandleModifiers(event)
    return
  }
  if (!doc || document.querySelector('dialog[open]') || document.querySelector('[popover]:popover-open') || event.target.isContentEditable) return
  if (mode === 'docs' && (event.target.id === 'docs-text' && (event.isComposing || docsComposing || event.keyCode === 229))) return
  if (mode === 'docs' && docsView === 'document' && !event.isComposing && !docsComposing) {
    const primary = event.ctrlKey || event.metaKey
    if (primary && (key === 's' || key === 'enter')) {
      event.preventDefault()
      saveDocsParagraph()
      return
    }
    if (event.target.id === 'docs-text') {
      const mark = primary && !event.altKey ? {b: 'bold', i: 'italic', u: 'underline'}[key]
        : event.altKey && event.shiftKey && event.code === 'Digit5' ? 'strike' : null
      if (mark) {
        event.preventDefault()
        formatDocsSelection(mark)
        return
      }
    }
    if (event.target.id === 'docs-text' && key === 'enter' && !event.shiftKey && !event.altKey) {
      event.preventDefault()
      const editor = event.target
      if (editor.readOnly || busy) return
      editor.setRangeText('\n', editor.selectionStart, editor.selectionEnd, 'end')
      writeDocsDraft('text', editor.value)
      saveDocsParagraph(true)
      return
    }
    if (event.target.id === 'docs-text') return
  }
  if (event.target.matches('input, select, textarea')) {
    if (event.key === 'Enter' && !event.target.closest('form')) event.target.blur()
    return
  }
  if (event.key === 'Escape' && cancelCanvasFrameResize()) {
    event.preventDefault()
    draw()
    return
  }
  if (event.key === 'Escape' && grouping) {
    if (busy) return
    grouping = false
    groupPicks.clear()
    panels()
    draw()
    return
  }
  if (event.key === 'Escape' && (pen || drag?.pointEdit)) {
    event.preventDefault()
    pen = drag = null
    draw()
    return
  }
  if (event.key === 'Enter' && tool === 'pen' && pen) {
    event.preventDefault()
    finishPen()
    return
  }
  if (activeRetouchSource()?.sampling && key === 'escape') {
    event.preventDefault()
    toggleRetouchSampling()
    return
  }
  if (supportsType() && tool === 'text' && event.target.id === 'stage' && key === 'enter'
    && !event.ctrlKey && !event.metaKey && !event.altKey) {
    event.preventDefault()
    const board = activeBoard()
    openTypeEditor({x: board.x + board.width / 2, y: board.y + board.height / 2})
    return
  }
  if (event.altKey && event.shiftKey && !event.ctrlKey && !event.metaKey &&
    (event.code === 'KeyO' || key === 'o') && doc.timeline && ['draw', 'video'].includes(mode)) {
    event.preventDefault()
    if (!event.repeat) toggleOnion()
    return
  }
  if (photoBrushKey(event, key)) return
  const primary = event.ctrlKey || event.metaKey
  const layerAction = !event.shiftKey && (
    primary && !event.altKey && key === 'd' ? 'duplicate'
      : !primary && event.altKey && key === 'arrowup' ? 'forward'
        : !primary && event.altKey && key === 'arrowdown' ? 'backward'
          : !primary && !event.altKey && (key === 'delete' || key === 'backspace') ? 'delete' : ''
  )
  if (layerAction) {
    if (['draw', 'photo'].includes(mode) && layerChange(layerAction)) event.preventDefault()
    return
  }
  if (mode === 'audio' && !event.ctrlKey && !event.metaKey && !event.altKey && key === ' '
    && !event.target.closest('button, a')) {
    event.preventDefault()
    toggleAudio()
    return
  }
  if (mode === 'video' && !event.ctrlKey && !event.metaKey && !event.altKey && [' ', 'arrowleft', 'arrowright'].includes(key)) {
    if (key !== ' ' || !event.target.closest('button, a')) {
      event.preventDefault()
      if (key === ' ') toggleVideo()
      else seekVideo(videoFrame + (key === 'arrowright' ? 1 : -1))
    }
    return
  }
  let action = {v: 'tool:select', a: 'tool:direct', p: 'tool:pen', h: 'tool:hand', r: 'tool:rectangle', e: 'tool:ellipse', z: 'tool:zoom',
    g: 'grid', b: 'bounds', '0': 'fit', '+': 'plus', '-': 'minus'}[key]
  if (supportsType() && key === 't') action = 'tool:text'
  if (mode === 'photo') action = {p: 'tool:brush', e: 'tool:eraser', s: 'tool:clone', j: event.shiftKey ? 'tool:repair' : 'tool:heal'}[key] ?? action
  if (event.ctrlKey || event.metaKey) action = key === 'z' ? (event.shiftKey ? 'redo' : 'undo') : undefined
  if (!event.altKey && action) {
    event.preventDefault()
    document.querySelector(`[data-action="${action}"]`)?.click()
  }
})

function boxBetween(x, y, endX, endY) {
  return {x: Math.round(Math.min(x, endX)), y: Math.round(Math.min(y, endY)),
    width: Math.max(1, Math.round(Math.abs(endX - x))), height: Math.max(1, Math.round(Math.abs(endY - y)))}
}

function startHandle(event, key, stage) {
  const frame = selectionFrame
  if (!frame) return
  const {id, x, y, width, height} = frame
  const parent = worldMatrices.get(parents.get(id)) || new DOMMatrix()
  const parentInverse = parent.inverse()
  const screenInverse = DOMMatrix.fromMatrix($('#art').getScreenCTM()).inverse()
  if (![parentInverse, screenInverse].every(matrix => matrixValues(matrix).every(Number.isFinite))) {
    say('This transform is too small or large for pointer editing')
    return
  }
  const origin = screenInverse.transformPoint({x: event.clientX, y: event.clientY})
  drag = {id, pointer: event.pointerId, revision: doc.revision, handle: {
    key, frame, parent, parentInverse, screenInverse, origin,
    center: {x: x + width / 2, y: y + height / 2},
    start: {x: event.clientX, y: event.clientY},
    last: null,
  }}
  stage.setPointerCapture(event.pointerId)
  stage.dataset.transforming = key
  event.preventDefault()
}

function moveHandle(clientX, clientY, shift, centerResize) {
  const handle = drag.handle
  handle.last = {clientX, clientY}
  if (!handle.started && Math.hypot(clientX - handle.start.x, clientY - handle.start.y) < 2) return
  handle.started = true
  const {key, frame, parent, parentInverse, screenInverse, origin, center} = handle
  const pointer = screenInverse.transformPoint({x: clientX, y: clientY})
  let change
  if (key === 'rotate') {
    const angle = point => Math.atan2(point.y - center.y, point.x - center.x)
    let turn = (angle(pointer) - angle(origin)) * 180 / Math.PI
    if (shift) turn = Math.round(turn / 15) * 15
    change = new DOMMatrix().translate(center.x, center.y).rotate(turn).translate(-center.x, -center.y)
  } else {
    const {x, y, width, height} = frame
    const west = key.endsWith('w'), north = key.startsWith('n')
    const pin = centerResize ? center : {x: x + (west ? width : 0), y: y + (north ? height : 0)}
    const dx = (west ? -1 : 1) * width / (centerResize ? 2 : 1)
    const dy = (north ? -1 : 1) * height / (centerResize ? 2 : 1)
    const px = pointer.x - origin.x, py = pointer.y - origin.y
    let sx = 1 + px / dx, sy = 1 + py / dy
    if (shift) {
      // Project the pointer movement onto the diagonal for uniform scaling.
      const length = Math.hypot(dx, dy)
      sx = sy = 1 + ((dx / length) * px + (dy / length) * py) / length
    }
    change = new DOMMatrix().translate(pin.x, pin.y)
      .scale(Math.max(0.001, sx), Math.max(0.001, sy)).translate(-pin.x, -pin.y)
  }
  const delta = parentInverse.multiply(change).multiply(parent)
  if (![change, delta].every(matrix => matrixValues(matrix).every(Number.isFinite))) return
  handle.delta = change.isIdentity ? null : delta
  handle.worldDelta = change.isIdentity ? null : change
  draw()
}

function updateHandleModifiers(event) {
  const last = drag?.handle?.last
  if (last) moveHandle(last.clientX, last.clientY, event.shiftKey, event.altKey)
}
document.addEventListener('keyup', event => {
  if (event.key === 'Shift' || event.key === 'Alt') updateHandleModifiers(event)
})

function endHandle(commit) {
  const stage = $('#stage')
  const {id, pointer, revision, handle: {delta}} = drag
  drag = null
  delete stage.dataset.transforming
  if (stage.hasPointerCapture(pointer)) stage.releasePointerCapture(pointer)
  if (commit && delta) {
    apply([{op: 'transform', id, matrix: matrixValues(delta)}], revision).finally(draw)
  } else draw()
}

document.addEventListener('pointerdown', event => {
  const stage = event.target.closest('#stage'), sheet = event.target.closest('#sheet')
  if (!doc || !stage || busy || drag || event.button !== 0 || event.target.closest('.tools')) return
  if (supportsType() && tool === 'text') {
    if (sheet) {
      const node = event.target.closest('[data-layer]')
      const layer = node && layers.get(node.dataset.layer)
      const screen = $('#art').getScreenCTM()
      const point = screen && new DOMPoint(event.clientX, event.clientY).matrixTransform(screen.inverse())
      if (point && Number.isFinite(point.x) && Number.isFinite(point.y)) {
        event.preventDefault()
        if (layer?.typography) openTypeEditor(null, layer, stage)
        else {
          const snap = value => Math.abs(value - Math.round(value)) <= .00005 ? Math.round(value) : value
          openTypeEditor({x: snap(point.x), y: snap(point.y)}, null, stage)
        }
      }
    }
    return
  }
  if (isPhotoBrush()) {
    if (sheet) startPhotoStroke(event, stage)
    return
  }
  const handle = event.target.closest('[data-handle]')
  if (handle) {
    if (tool === 'select') startHandle(event, handle.dataset.handle, stage)
    return
  }
  if (tool === 'zoom') { changeZoom(event.shiftKey ? .8 : 1.25); return }
  const hit = event.target.closest('.point-hit')
  const shape = event.target.closest('[data-layer], [data-mask-stroke]')
  const id = hit ? doc.selection : shape?.dataset.layer || shape?.dataset.maskStroke
  const layer = doc.layers.find(layer => layer.id === id)
  if (grouping && supportsArrange() && tool === 'select') {
    if (layer) {
      if (groupPicks.has(layer.id)) groupPicks.delete(layer.id)
      else groupPicks.add(layer.id)
      booleanError = ''
      panels()
      draw()
    }
    return
  }
  if (mode === 'video' && tool === 'select') {
    if (layer) { stopVideo(false); focusLeaf(layer.id) }
    return
  }
  if (tool === 'direct' && !hit) {
    if (layer) focusLeaf(layer.id)
    return
  }
  if ((tool === 'pen' && !sheet) || (hit && layer?.locked)) return
  const creating = sheet && (tool === 'rectangle' || tool === 'ellipse')
  if (tool !== 'hand' && tool !== 'pen' && !creating && !layer) return
  const inverse = layer && worldMatrices.get(layer.id).inverse()
  if (!creating && layer && (hit || tool === 'select') && !matrixValues(inverse).every(Number.isFinite)) {
    say('This transform is too small or large for pointer editing')
    return
  }
  if (tool !== 'hand') focusedGroup = null
  const rect = $('#sheet').getBoundingClientRect(), board = activeBoard()
  const pixel = board.width / rect.width
  drag = {pointer: event.pointerId, sx: event.clientX, sy: event.clientY, pixel, revision: doc.revision,
    id: layer?.id, layer, inverse, creating, hand: tool === 'hand', pan: [...pan],
    x: board.x + (event.clientX - rect.left) * pixel, y: board.y + (event.clientY - rect.top) * pixel}
  if (tool === 'pen') {
    pen ||= {anchors: [], revision: doc.revision}
    drag.penAnchor = {x: drag.x, y: drag.y}
    drag.closePen = pen.anchors.length >= 3 && closeTo(pen.anchors[0], drag.penAnchor, pixel, 8)
    drag.duplicateAnchor = closeTo(pen.anchors.at(-1), drag.penAnchor, pixel, 5)
      && event.timeStamp - (pen.lastClick || 0) < 500
    drawPathOverlay()
  } else if (hit) {
    const segment = Number(hit.dataset.segment), point = Number(hit.dataset.point)
    const origin = segmentsOf(layer.d)[segment].points[point]
    drag.pointEdit = {segment, point, origin}
    drawPathOverlay()
  } else if (!drag.hand && !creating) { panels(); draw() }
  if (drag.hand) stage.classList.add('dragging')
  stage.setPointerCapture(event.pointerId)
})

document.addEventListener('pointermove', event => {
  if (isPhotoBrush()) { movePhotoBrush(event); return }
  if (drag?.pointer !== event.pointerId) return
  if (drag.handle) {
    moveHandle(event.clientX, event.clientY, event.shiftKey, event.altKey)
    return
  }
  const dx = event.clientX - drag.sx, dy = event.clientY - drag.sy
  if (drag.hand) { pan = [drag.pan[0] + dx, drag.pan[1] + dy]; view(); return }
  if (drag.penAnchor) {
    if (!drag.closePen && Math.hypot(dx, dy) >= 3) drag.penAnchor.tangent = [dx * drag.pixel, dy * drag.pixel]
    drawPathOverlay()
    return
  }
  const vector = drag.inverse?.transformPoint({x: dx * drag.pixel, y: dy * drag.pixel, w: 0})
  if (drag.pointEdit) {
    const edit = drag.pointEdit
    if (!edit.preview && Math.hypot(dx, dy) < 2) return
    const [sx, sy] = pathScale(drag.layer)
    const [x, y] = edit.origin
    edit.value = [roundCoordinate(x + vector.x / sx), roundCoordinate(y + vector.y / sy)]
    const segments = segmentsOf(drag.layer.d)
    edit.preview = segments.map((segment, index) => index !== edit.segment ? segment : {
      command: segment.command, points: segment.points.map((point, index) => index === edit.point ? edit.value : point),
    })
    draw()
    return
  }
  if (Math.abs(dx) + Math.abs(dy) < 3 && !preview) return
  if (drag.creating) {
    preview = {id: '', kind: tool, visible: true, fill: '#AB86CA', opacity: 1,
      ...boxBetween(drag.x, drag.y, drag.x + drag.pixel * dx, drag.y + drag.pixel * dy)}
  } else if (!drag.layer.locked) {
    preview = {x: Math.round((drag.layer.x + vector.x) * 100) / 100,
      y: Math.round((drag.layer.y + vector.y) * 100) / 100}
  }
  draw()
})

function finish(event) {
  if (drag?.pointer !== event.pointerId) return
  if (drag.brush) { endPhotoStroke(event.type === 'pointerup', event); return }
  if (drag.handle) {
    if (event.type === 'pointerup') {
      moveHandle(event.clientX, event.clientY, event.shiftKey, event.altKey)
      endHandle(true)
    } else endHandle(false)
    return
  }
  const {id, creating, revision, hand, penAnchor, closePen, duplicateAnchor, pointEdit} = drag, final = preview
  drag = preview = null
  $('#stage').classList.remove('dragging')
  panels()
  draw()
  if (event.type === 'pointercancel' || hand) return
  if (penAnchor) {
    if (closePen && !penAnchor.tangent) { finishPen(true); return }
    if (duplicateAnchor && !penAnchor.tangent) { finishPen(); return }
    pen.anchors.push(penAnchor)
    pen.lastClick = event.timeStamp
    drawPathOverlay()
    return
  }
  if (pointEdit) {
    if (pointEdit.value) {
      const [x, y] = pointEdit.value
      apply([{op: 'move_point', id, segment: pointEdit.segment, point: pointEdit.point, x, y}], revision)
    }
    return
  }
  if (creating && final) {
    const {kind, x, y, width, height, fill} = final
    const newId = uniqueLayerId(kind)
    setTool('select')
    apply([{op: 'create', kind, id: newId, x, y, width, height, fill}, {op: 'select', id: newId}], revision)
  } else if (id) {
    const changes = []
    if (id !== doc.selection) changes.push({op: 'select', id})
    if (final) changes.push({op: 'move', id, x: final.x, y: final.y})
    if (changes.length) apply(changes, revision)
  }
}
document.addEventListener('pointerup', finish)
document.addEventListener('pointercancel', finish)
document.addEventListener('lostpointercapture', event => {
  if (drag?.brush && drag.pointer === event.pointerId) endPhotoStroke(false)
  if (drag?.handle && drag.pointer === event.pointerId) endHandle(false)
})

const editingField = () => docsComposing || document.activeElement?.matches('#inspector :is(input:not(#canvas-frame-wrap,#project-color-collection), textarea, select:not(#video-link-clip,#canvas-frame-item-member,#canvas-frame-lines,#prototype-layer,#prototype-action,#prototype-target,#project-color-token,#project-color-layer,#project-color-field,#project-color-bind-token,#project-color-mode,#project-color-mode-from)), #inspector :is([data-board-form], [data-raster-adjust], [data-video-settings], [data-video-key], [data-video-span], [data-audio-edit]) button:not(#video-keep-area)')

async function refresh() {
  if (busy || drag || videoPathDrag || polling || document.hidden || editingField()) return
  polling = true
  const epoch = stateReadEpoch
  const stillCurrent = () => epoch === stateReadEpoch && !busy && !drag && !videoPathDrag && !editingField()
  try {
    const snapshot = await readState(stateTag)
    if (!stillCurrent()) return
    if (snapshot) {
      if (!doc) {
        project = await request(projectPrefix + '/setup')
        if (!stillCurrent()) return
        mount()
      }
      if (!doc || snapshot.next.revision > doc.revision || snapshot.tag !== stateTag) acceptState(snapshot)
    }
    connection('Saved locally')
  } catch (error) {
    if (!stillCurrent()) return
    if (doc) connection('Disconnected', true)
    else {
      const loading = $('.loading')
      if (loading) loading.textContent = error.message
      else say(error.message)
    }
  } finally {
    polling = false
  }
}
refresh()
setInterval(refresh, 650)
