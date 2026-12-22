// Sculpt's drafting view uses the native sketch state and shared edit batch.
const Drafting = (() => {
  const tools = [['select', 'Select'], ['line', 'Line'], ['rectangle', 'Rectangle'], ['circle', 'Circle']]
  const unitNames = {mm: 'Millimetres', cm: 'Centimetres', in: 'Inches'}
  const instructions = {
    select: 'Select an entity to edit its geometry.',
    line: 'Choose the start and end. Snapped endpoints stay linked.',
    rectangle: 'Choose a lower-left anchor, then the upper-right corner.',
    circle: 'Choose a centre, then set the radius by clicking the rim.',
  }
  let host, view, camera, tool = 'select', snapsOn = true
  let layerId = 'drawing', entityId, selectedLayer
  let first, cursor, pointerId, panStart, moved, pending, saving = false, exportWorking = false
  let layerEditor = false, dimensionEditor = false, entityEditor = false, newKind = 'rectangle'
  let formsLeft, formsRight
  const $ = selector => document.querySelector(selector)
  const state = () => host.snapshot()
  const sketch = () => state()?.sketch
  const active = doc => view ?? Boolean(doc?.sketch)
  const html = value => String(value).replace(/[&<>"']/g, char => ({
    '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;',
  })[char])
  const unit = () => sketch()?.unit || 'mm'
  const unitScale = () => sketch()?.millimetres_per_unit || 1
  const displayNumber = value => String(Number(value.toPrecision(12)))
  const geometryName = kind => kind === 'arc' ? 'Arc' : tools.find(([id]) => id === kind)?.[1] ?? kind

  const unitOptions = current => Object.entries(unitNames).map(([id, name]) =>
    `<option value="${id}" ${id === current ? 'selected' : ''}>${name} (${id})</option>`).join('')

  function markup() {
    return `<section id="cad-stage" aria-label="Sculpt drafting" hidden>
      <header class="cad-toolbar">
        <div class="cad-mode">
          <button type="button" data-action="sculpt-mesh-view">3D model</button>
          <button type="button" data-stencil-open aria-haspopup="dialog">Stencil</button>
          <strong>Drafting</strong>
          <button type="button" data-open-material-graph>Material graph</button>
        </div>
        <div id="cad-tools" class="cad-tools" role="group" aria-label="Drafting tools" hidden>
          ${tools.map(([id, name]) => `<button type="button" data-cad-action="tool" data-tool="${id}" aria-pressed="${id === 'select'}">${name}</button>`).join('')}
        </div>
        <div id="cad-controls" class="cad-controls" hidden>
          <label class="cad-snap-toggle"><input id="cad-object-snaps" type="checkbox" checked>Object snaps</label>
          <button type="button" data-cad-action="zoom-out" aria-label="Zoom out">−</button>
          <button type="button" data-cad-action="zoom-in" aria-label="Zoom in">+</button>
          <button type="button" data-cad-action="window" aria-haspopup="dialog">Window selection…</button>
          <button type="button" data-cad-action="boundary" aria-haspopup="dialog">Trim or extend…</button>
          <button type="button" data-cad-action="offset" aria-haspopup="dialog">Offset…</button>
          <button type="button" data-cad-action="corner" aria-haspopup="dialog">Treat corner…</button>
          <button type="button" data-cad-action="construct-arc" aria-haspopup="dialog">Construct arc…</button>
          <button type="button" id="cad-fit" data-cad-action="fit">Fit drawing</button>
        </div>
      </header>
      <div id="cad-empty" class="cad-empty" hidden>
        <svg aria-hidden="true" viewBox="0 0 88 56" fill="none"><rect x="9" y="10" width="70" height="36" rx="2" stroke="currentColor"/><circle cx="24" cy="28" r="6" stroke="currentColor"/><circle cx="64" cy="28" r="6" stroke="currentColor"/><path d="M44 4V52M2 28H86" stroke="currentColor" stroke-dasharray="3 4" opacity=".5"/></svg>
        <h2>Create a sketch</h2>
        <form data-cad-form="init">
          <label>Units <select name="unit">${unitOptions('mm')}</select></label>
          <button type="submit" id="cad-create" class="cta">Create sketch</button>
        </form>
        <button type="button" id="cad-dxf-import">Import DXF</button>
        <input type="file" id="cad-dxf-input" accept=".dxf,application/dxf" hidden>
        <button type="button" id="cad-dwg-import">Import DWG</button>
        <input type="file" id="cad-dwg-input" accept=".dwg,application/acad" hidden>
      </div>
      <div id="cad-sheet" class="cad-sheet" hidden>
        <svg id="cad-board" tabindex="0" role="img" aria-label="Drafting board" aria-describedby="cad-instruction" viewBox="-10 -65 100 75">
          <defs><pattern id="cad-grid" patternUnits="userSpaceOnUse"><path fill="none" stroke="#c7d3dc" vector-effect="non-scaling-stroke"/></pattern></defs>
          <rect id="cad-grid-fill" fill="url(#cad-grid)"/>
          <g id="cad-axes" aria-hidden="true"></g>
          <g id="cad-entities" transform="scale(1 -1)"></g>
          <g id="cad-preview" transform="scale(1 -1)" aria-hidden="true"></g>
        </svg>
      </div>
      <footer class="cad-status" id="cad-status" hidden>
        <span id="cad-instruction"></span><output id="cad-coordinates"></output>
      </footer>
      ${DraftDxf.markup()}${DraftLayerStates.markup()}${cornerDialog()}${offsetDialog()}${boundaryDialog()}${windowDialog()}${DraftArcs.markup()}
    </section>`
  }

  function mount(app) {
    host = app
    const stage = $('#cad-stage'), board = $('#cad-board')
    formsLeft = $('#layers')
    formsRight = $('#inspector')
    DraftDetails.mount({...app, commit, panels:refreshPanels})
    DraftDxf.mount(app)
    DraftLayerStates.mount(app)
    DraftArcs.mount({...app,shape:svgShape,created:id=>{
      entityId=id
      refreshPanels()
      draw()
      host.notify('Arc saved.')
    }})
    for (const target of [stage, formsLeft, formsRight]) {
      target.addEventListener('click', click)
      target.addEventListener('submit', submit)
      target.addEventListener('change', change)
    }
    board.addEventListener('pointermove', pointerMove)
    board.addEventListener('pointerleave', () => {
      if (pointerId === undefined) { cursor = null; paintCursor() }
    })
    board.addEventListener('pointerdown', pointerDown)
    board.addEventListener('pointerup', pointerUp)
    board.addEventListener('pointercancel', releasePan)
    board.addEventListener('wheel', wheel, {passive: false})
    board.addEventListener('contextmenu', event => event.preventDefault())
    board.addEventListener('keydown', event => {
      if (event.key === 'Escape') { first = null; chooseTool('select'); event.stopPropagation() }
      else if (event.key === '0') { fit(); event.preventDefault() }
    })
  }

  function selectView(drafting) {
    view = drafting
    first = cursor = null
    releasePan()
  }

  function panelTitle(title, action, label) {
    return `<header class="cad-panel-title"><h3>${title}</h3>${action ? `<button type="button" data-cad-action="${action}">${label}</button>` : ''}</header>`
  }

  function layerList() {
    const layers = sketch()?.layers ?? []
    return `<div class="cad-panel">${panelTitle('Layers', 'new-layer', 'Add layer')}
      <button type="button" data-cad-action="layer-states" aria-haspopup="dialog">Layer states…</button>
      <div class="cad-layers">${[...layers].reverse().map(layer => `<div class="cad-layer ${layer.id === layerId ? 'cad-layer-current' : ''}">
        <button type="button" class="cad-layer-select" data-cad-action="layer" data-id="${layer.id}" aria-pressed="${layer.id === layerId}">
          <span class="cad-swatch" style="--layer-color:${layer.color}"></span>
          <span>${html(layer.name)}${layer.locked ? '<small>Locked</small>' : ''}</span>
        </button>
        <button type="button" data-cad-action="visibility" data-id="${layer.id}" aria-label="${layer.visible ? 'Hide' : 'Show'} ${html(layer.name)}">${layer.visible ? 'Hide' : 'Show'}</button>
      </div>`).join('')}</div>
      ${layerEditor ? `<form class="cad-form" data-cad-form="add-layer" data-revision="${state().revision}">
        <label>Name<input name="name" required maxlength="128"></label>
        <label>Color<input name="color" type="color" value="#087d78"></label>
        <div class="cad-form-actions"><button type="submit">Create layer</button><button type="button" data-cad-action="new-layer">Cancel</button></div>
      </form>` : ''}
      <details ${selectedLayer === layerId ? 'open' : ''}><summary>Layer properties</summary>${layerProperties()}</details>
    </div>`
  }

  function layerProperties() {
    const layer = sketch().layers.find(item => item.id === layerId)
    if (!layer) return ''
    const count = sketch().entities.filter(item => item.layer === layerId).length
    return `<form class="cad-form" data-cad-form="set-layer" data-id="${layerId}" data-revision="${state().revision}">
      <label>Name<input name="name" value="${html(layer.name)}" required maxlength="128"></label>
      <label>Color<input name="color" type="color" value="${layer.color}"></label>
      <label>Stack position<input name="index" type="number" min="0" max="${sketch().layers.length-1}" value="${sketch().layers.indexOf(layer)}" required></label>
      <label class="cad-check"><input name="locked" type="checkbox" ${layer.locked ? 'checked' : ''}>Lock geometry</label>
      <div class="cad-form-actions"><button type="submit">Save layer</button>
        <button type="button" data-cad-action="remove" data-kind="layer" data-id="${layerId}" ${count || layer.locked || sketch().layers.length === 1 ? 'disabled' : ''}>Remove empty layer</button></div>
    </form>`
  }

  function dimensions() {
    const dimensions = sketch().dimensions
    return `<section class="cad-panel">${panelTitle('Driving dimensions', 'new-dimension', 'Add')}
      ${dimensions.length ? '' : '<p class="muted">Add a length to drive an entity’s size or position.</p>'}
      <div class="cad-dimensions">${dimensions.map(dimension => `<form class="cad-dimension" data-cad-form="set-dimension" data-id="${dimension.id}" data-revision="${state().revision}">
        <label>${html(dimension.name)}<span class="cad-id">@${dimension.id}</span>
          <span class="cad-unit-input"><input name="value" type="number" step="any" required value="${displayNumber(dimension.value_mm / unitScale())}"><span>${unit()}</span></span>
        </label>
        <div class="cad-form-actions"><button type="submit">Apply</button>
          <button type="button" data-cad-action="remove" data-kind="dimension" data-id="${dimension.id}">Remove</button></div>
      </form>`).join('')}</div>
      ${dimensionEditor ? `<form class="cad-form" data-cad-form="add-dimension" data-revision="${state().revision}">
        <label>Name<input name="name" required maxlength="128"></label>
        <label>Value (${unit()})<input name="value" type="number" step="any" required></label>
        <div class="cad-form-actions"><button type="submit">Create dimension</button><button type="button" data-cad-action="new-dimension">Cancel</button></div>
      </form>` : ''}
    </section>`
  }

  function writeMeasure(value = 0) {
    if (typeof value === 'number') return displayNumber(value / unitScale())
    return '@' + value.dimension + (value.scale === undefined || value.scale === 1 ? '' : '*' + value.scale)
  }

  function pointFields(key, label, point = [0, 0]) {
    const target = Array.isArray(point) ? null : point
    const [x, y] = target?.offset ?? (target ? [0, 0] : point)
    return `<fieldset class="cad-point-fields"><legend>${label}</legend>
      <label>Object snap<input name="${key}Snap" value="${target ? target.entity + '.' + target.feature : ''}" placeholder="Optional" list="cad-snap-list" autocomplete="off"></label>
      <div class="cad-pair"><label>${target ? 'Offset X' : 'X or offset X'}<input name="${key}X" value="${html(writeMeasure(x))}" required></label>
        <label>${target ? 'Offset Y' : 'Y or offset Y'}<input name="${key}Y" value="${html(writeMeasure(y))}" required></label></div>
    </fieldset>`
  }

  function geometryFields(kind, geometry) {
    const measure = (name, label, value, fallback) =>
      `<label>${label}<input name="${name}" value="${html(value === undefined ? fallback : writeMeasure(value))}" required></label>`
    if (kind === 'line') return pointFields('from', 'Start', geometry?.from) + pointFields('to', 'End', geometry?.to ?? [10 * unitScale(), 0])
    if (kind === 'rectangle') return pointFields('origin', 'Lower-left corner', geometry?.origin) +
      `<div class="cad-pair">${measure('width', 'Width', geometry?.width, 25)}${measure('height', 'Height', geometry?.height, 15)}</div>`
    const radius=pointFields('center', 'Centre', geometry?.center) + measure('radius', 'Radius', geometry?.radius, 5)
    if (kind !== 'arc') return radius
    return radius+`<div class="cad-pair">
      <label>Start angle<input type="number" step="any" name="startAngle" value="${geometry.start_angle}" required></label>
      <label>Sweep angle<input type="number" step="any" name="sweepAngle" value="${geometry.sweep_angle}" required></label>
    </div>`
  }

  function parallelForm(entity, locked) {
    if (entity?.geometry.kind !== 'line') return ''
    const lines = sketch().entities.filter(item=>item.geometry.kind==='line' && item.id!==entity.id)
    const relation = sketch().parallel_constraints?.find(item=>item.follower===entity.id)
    if (!lines.length) return ''
    return `<form class="cad-form cad-parallel-form" data-cad-form="set-parallel" data-id="${entity.id}" data-revision="${state().revision}">
      <fieldset ${locked?'disabled':''}>
        <legend>Parallel constraint</legend>
        <label>Driver line<select name="driver" required><option value="">Choose a line</option>
          ${lines.map(item=>`<option value="${item.id}" ${relation?.driver===item.id?'selected':''}>${item.id}</option>`).join('')}
        </select></label>
        <label>Anchored endpoint<select name="anchor">
          <option value="start" ${relation?.anchor==='end'?'':'selected'}>Start</option>
          <option value="end" ${relation?.anchor==='end'?'selected':''}>End</option>
        </select></label>
        <label>Direction<select name="direction">
          <option value="">Choose from current geometry</option>
          <option value="same" ${relation?.direction==='same'?'selected':''}>Same as driver</option>
          <option value="opposite" ${relation?.direction==='opposite'?'selected':''}>Opposite to driver</option>
        </select></label>
        <div class="cad-form-actions">
          <button type="submit">Save parallel constraint</button>
          ${relation?'<button type="button" data-cad-action="clear-parallel">Remove parallel constraint</button>':''}
        </div>
      </fieldset>
    </form>`
  }

  function entities() {
    const entity = sketch().entities.find(item => item.id === entityId)
    const resolved = sketch().resolved.find(item => item.id === entityId)
    const editable = entityEditor || Boolean(entity)
    const kind = entity?.geometry.kind ?? newKind
    const locked = sketch().layers.find(item => item.id === entity?.layer)?.locked
    const snaps = sketch().resolved.flatMap(item => item.snaps.map(snap => `${item.id}.${snap.feature}`))
    const options = sketch().entities.map(item =>
      `<option value="${item.id}" ${item.id === entityId ? 'selected' : ''}>${geometryName(item.geometry.kind)} · ${item.id}</option>`).join('')
    return `<section class="cad-panel">${panelTitle('Geometry', 'new-entity', 'Add')}
      <label class="cad-field">Entity<select data-cad-select="entity"><option value="">Select entity</option>${options}</select></label>
      ${resolved ? `<p class="cad-geometry-summary">${summary(resolved.geometry)}</p>` : ''}
      ${editable ? `<form class="cad-form" data-cad-form="${entity ? 'set-entity' : 'add-entity'}" data-id="${entity?.id ?? ''}" data-revision="${state().revision}">
        <fieldset ${locked ? 'disabled' : ''}>
          ${entity ? '' : `<label>Shape<select name="kind" data-cad-select="kind">${tools.slice(1).map(([id, label]) =>
            `<option value="${id}" ${id === kind ? 'selected' : ''}>${label}</option>`).join('')}</select></label>`}
          <label>Layer<select name="layer">${sketch().layers.map(layer =>
            `<option value="${layer.id}" ${layer.id === (entity?.layer ?? layerId) ? 'selected' : ''} ${layer.locked ? 'disabled' : ''}>${html(layer.name)}</option>`).join('')}</select></label>
          ${geometryFields(kind, entity?.geometry)}
          <p class="muted">Enter a value in ${unit()}, or use <code>@dimension</code> or <code>@dimension*0.5</code>.</p>
          <div class="cad-form-actions"><button type="submit">${entity ? 'Save geometry' : 'Create entity'}</button>
            ${entity ? `<button type="button" data-cad-action="remove" data-kind="entity" data-id="${entity.id}">Remove</button>` : ''}
          </div>
        </fieldset>
      </form><datalist id="cad-snap-list">${snaps.map(snap => `<option value="${snap}"></option>`).join('')}</datalist>` : ''}
      ${parallelForm(entity,locked)}
    </section>`
  }

  function summary(geometry) {
    const m = value => displayNumber(value / unitScale())
    const at = point => point.map(m).join(', ')
    if (geometry.kind === 'arc') {
      const arc=geometry.arc
      return `Centre (${at(arc.center)}) · radius ${m(arc.radius)} ${unit()} · sweep ${displayNumber(arc.sweep_angle)}°`
    }
    if (geometry.kind === 'circle') return `Centre (${at(geometry.center)}) · radius ${m(geometry.radius)} ${unit()}`
    if (geometry.kind === 'line') return `(${at(geometry.from)}) → (${at(geometry.to)}) ${unit()}`
    return `${m(geometry.width)} × ${m(geometry.height)} ${unit()} · origin (${at(geometry.origin)})`
  }

  function pendingMarkup() {
    if (!pending) return ''
    const changes = pending.edit
    const saved = changes.action === 'set_dimension'
      ? sketch()?.dimensions.find(item => item.id === changes.id)?.value_mm
      : null
    const conflict = pending.revision !== state().revision
    const attempted = changes.action === 'detail'
      ? DraftDetails.review(changes.edit,pending.unit,pending.revision,conflict)
      : `<details><summary>Attempted change at revision ${pending.revision}</summary><pre>${html(JSON.stringify(changes, null, 2))}</pre></details>`
    return `<section class="cad-notice">
      <p role="alert">${html(pending.error)}</p>
      ${saved != null ? `<p>Saved value ${displayNumber(saved / unitScale())} ${unit()} · Attempted ${html(changes.value)} ${pending.unit}</p>` : ''}
      ${attempted}
      <div class="cad-form-actions">
        ${conflict && pending.unit === unit() ? pending.review === state().revision
          ? '<button type="button" data-cad-action="retry">Apply to reviewed revision</button>'
          : '<button type="button" data-cad-action="review">Review latest</button>' : ''}
        <button type="button" data-cad-action="discard">Discard</button>
      </div>
    </section>`
  }

  function panels(left, right) {
    DraftLayerStates.sync()
    if (!sketch()) {
      left.innerHTML = '<div class="cad-panel"><h3>Layers</h3></div>'
      right.innerHTML = pendingMarkup()
      return
    }
    if (!sketch().layers.some(item => item.id === layerId)) layerId = sketch().layers[0].id
    if (!sketch().entities.some(item => item.id === entityId)) entityId = null
    // Restore focused input when a save or a poll replaces the inspector.
    const current = document.activeElement
    const formKey = current?.closest('[data-cad-form], [data-cad-detail-form]')?.dataset
    const field = current?.name
    left.innerHTML = layerList()
    right.innerHTML = `<div class="cad-inspector">${pendingMarkup()}
      <div class="cad-project-bar"><label>Units<select data-cad-select="unit">${unitOptions(unit())}</select></label>
        <button type="button" id="cad-download" data-cad-action="export" ${exportWorking ? 'disabled' : ''}>Export SVG</button>
        <button type="button" id="cad-dxf-export">Export DXF</button>
        <button type="button" id="cad-dwg-export">Export DWG</button></div>
      <details class="cad-mobile-layers"><summary>Sketch layers</summary>${layerList()}</details>
      ${dimensions()}${entities()}${DraftDetails.panel(layerId)}</div>`
    if (field && formKey) {
      const selector = formKey.cadDetailForm ? `[data-cad-detail-form="${formKey.cadDetailForm}"]` : `[data-cad-form="${formKey.cadForm}"]${formKey.id ? '[data-id="' + formKey.id + '"]' : ''}`
      const elements = (right.querySelector(selector) ?? left.querySelector(selector))?.elements
      const control = elements?.namedItem(field)
      const target = control instanceof RadioNodeList ? [...control].find(item => item.value === current.value) : control
      target?.focus({preventScroll: true})
    }
  }

  function refreshPanels() {
    if (host.visible()) panels(formsLeft, formsRight)
  }

  function measure(value) {
    const input = String(value ?? '').trim()
    const reference = input.match(/^@([a-z_][a-z0-9_.-]*)(?:\s*\*\s*(\S+))?$/i)
    if (reference) {
      const scale = reference[2] === undefined ? 1 : Number(reference[2])
      if (!Number.isFinite(scale)) throw Error('Enter a finite dimension multiplier.')
      return {dimension: reference[1], scale}
    }
    const literal = Number(input)
    if (!input || !Number.isFinite(literal)) throw Error('Enter a number or a driving dimension such as @width.')
    return literal
  }

  function point(fields, key) {
    const xy = [measure(fields.get(key + 'X')), measure(fields.get(key + 'Y'))]
    const target = fields.get(key + 'Snap').trim()
    if (!target) return xy
    const split = target.lastIndexOf('.')
    if (split <= 0 || split === target.length - 1) throw Error('Choose an object snap such as body.top-right.')
    return {entity: target.slice(0, split), feature: target.slice(split + 1), offset: xy}
  }

  function idFor(text, existing) {
    const base = text.normalize('NFKD').toLowerCase().replace(/[^a-z0-9_.-]+/g, '-').replace(/^[^a-z_]+/, '').replace(/-+$/, '').slice(0, 36) || 'item'
    const taken = new Set(existing.map(item => item.id))
    let id = base, n = 1
    while (taken.has(id)) id = base + '-' + ++n
    return id
  }

  const operation = (action, fields = {}) => ({action, ...fields})

  async function commit(edit, revision = state().revision) {
    if (saving) return false
    saving = true
    const attemptedUnit = unit()
    let error = ''
    const saved = await host.commit(edit, revision, message => { error = message })
    pending = saved ? null : {edit, revision, unit: attemptedUnit, error: error || 'The edit was not saved.'}
    saving = false
    refreshPanels()
    return saved
  }

  async function submit(event) {
    const form = event.target.closest('[data-cad-form]')
    if (!form || !host.visible()) return
    event.preventDefault()
    const action = form.dataset.cadForm, fields = new FormData(form), id = form.dataset.id
    const revision = Number(form.dataset.revision ?? state().revision)
    let edit
    try {
      if (action === 'init') edit = operation('init', {unit: fields.get('unit')})
      else if (action === 'add-layer') {
        const name = fields.get('name').trim()
        edit = operation('add_layer', {id: idFor(name, sketch().layers), name, color: fields.get('color')})
      } else if (action === 'set-layer') {
        edit = operation('set_layer', {id, name: fields.get('name').trim(), color: fields.get('color'),
          locked: fields.has('locked'), index: Number(fields.get('index'))})
      } else if (action === 'add-dimension' || action === 'set-dimension') {
        const value = Number(fields.get('value'))
        if (!Number.isFinite(value) || value <= 0) throw Error('Enter a positive driving length.')
        if (action === 'add-dimension') {
          const name = fields.get('name').trim()
          edit = operation('add_dimension', {id: idFor(name, sketch().dimensions), name, value})
        } else edit = operation('set_dimension', {id, value})
      } else if (action === 'set-parallel') {
        const direction = fields.get('direction')
        edit = operation('set_parallel', {follower:id,driver:fields.get('driver'),anchor:fields.get('anchor'),
          ...(direction ? {direction} : {})})
      } else if (action === 'add-entity' || action === 'set-entity') {
        const kind = action === 'add-entity' ? newKind : sketch().entities.find(item => item.id === id)?.geometry.kind
        const geometry = readGeometry(kind, fields)
        edit = operation(action === 'add-entity' ? 'add_entity' : 'set_entity',
          {id: id || idFor(kind, sketch().entities), layer: fields.get('layer'), geometry})
      }
      if (!edit) return
      if (await commit(edit, revision)) {
        if (action === 'add-layer') { layerId = edit.id; layerEditor = false }
        if (action === 'add-dimension') dimensionEditor = false
        if (action === 'set-layer') selectedLayer = id
        if (action === 'add-entity') { entityId = edit.id; entityEditor = false }
        refreshPanels()
        draw()
      }
    } catch (error) { host.notify(error.message) }
  }

  function offsetDialog() {
    return `<dialog id="cad-offset-dialog" aria-labelledby="cad-offset-heading">
      <header class="cad-panel-title"><h2 id="cad-offset-heading">Offset copy</h2><button type="button" data-offset-close>Close</button></header>
      <form data-offset-form>
        <label>Source entity<select name="source" required></select></label>
        <label>New entity ID<input name="id" maxlength="48" required></label>
        <label>Target layer<select name="layer" required></select></label>
        <label><span>Distance <span data-offset-unit></span></span><input name="distance" type="number" min="0" step="any" value="5" required></label>
        <fieldset class="cad-offset-side">
          <legend>Side point</legend>
          <label>X<input name="sideX" type="number" step="any" required></label>
          <label>Y<input name="sideY" type="number" step="any" required></label>
        </fieldset>
        <div class="cad-form-actions">
          <button type="submit" data-offset-review>Preview offset</button>
          <button type="button" data-offset-apply disabled>Apply offset</button>
        </div>
      </form>
      <svg role="img" aria-label="Offset drawing. Click a side, or use the coordinate fields." data-offset-preview></svg>
      <p role="status" data-offset-status></p>
      <button type="button" data-offset-reload>Reload sketch</button>
    </dialog>`
  }

  function offsetSources() {
    const current=sketch()
    if (!current) return []
    const available=new Set(current.layers.filter(layer=>layer.visible && !layer.locked).map(layer=>layer.id))
    return current.resolved.filter(entity=>available.has(entity.layer))
  }

  function offsetBounds(geometry) {
    if(geometry.kind==='line') return [geometry.from,geometry.to]
    if(geometry.kind==='rectangle') {
      const [x,y]=geometry.origin
      return [[x,y],[x+geometry.width,y+geometry.height]]
    }
    const {center:[x,y],radius}=geometry.arc ?? geometry
    return [[x-radius,y-radius],[x+radius,y+radius]]
  }

  function openOffset(trigger) {
    const dialog=$('#cad-offset-dialog'), form=dialog.querySelector('[data-offset-form]'), fields=form.elements
    const find=name=>dialog.querySelector('[data-offset-'+name+']')
    const svg=find('preview'), status=find('status'), apply=find('apply')
    const prefix=host.prefix()
    const sourceLayer=':source'
    let revision, scale, sources, review, ticket=0, busy=false
    function paint(plan) {
      const source=plan?.source_geometry ?? sources.find(entity=>entity.id===fields.source.value)?.geometry
      if(!source) {svg.replaceChildren();return}
      const points=[...offsetBounds(source),...(plan ? offsetBounds(plan.geometry) : [])]
      const xs=points.map(([x])=>x), ys=points.map(([,y])=>-y)
      const x=Math.min(...xs), y=Math.min(...ys), w=Math.max(...xs)-x, h=Math.max(...ys)-y
      const pad=Math.max(w,h)*.24
      svg.setAttribute('viewBox',`${x-pad} ${y-pad} ${w+2*pad} ${h+2*pad}`)
      const line='vector-effect="non-scaling-stroke" stroke-width="2"'
      const copy=plan ? svgShape(plan.geometry,line+' stroke="#399be7"') : ''
      svg.innerHTML=`<g fill="none" transform="scale(1 -1)">${svgShape(source,line+' stroke="currentColor"')}${copy}</g>`
    }
    function invalidate() {
      ticket++
      review=null
      apply.disabled=true
      status.textContent=''
      paint()
    }
    function refresh(source, layer) {
      sources=offsetSources()
      fields.source.replaceChildren(new Option('Choose a source',''),...sources.map(entity=>
        new Option(`${entity.id} · ${geometryName(entity.geometry.kind)}`,entity.id)))
      fields.source.value=sources.some(entity=>entity.id===source) ? source : ''
      fields.layer.replaceChildren(new Option('Choose a target layer',''),new Option('Same as source',sourceLayer),
        ...(sketch()?.layers ?? []).filter(item=>item.visible&&!item.locked).map(item=>new Option(item.name,item.id)))
      fields.layer.value=[...fields.layer.options].some(option=>option.value===layer) ? layer : ''
      revision=state().revision
      scale=unitScale()
      find('unit').textContent=`(${unit()})`
      invalidate()
    }
    async function post(action,request) {
      const response=await fetch(prefix+'/'+action+'-sketch-offset',{method:'POST',headers:{'Content-Type':'application/json'},
        body:JSON.stringify({revision,request})})
      const body=await response.json()
      if(!response.ok) throw Error(body.error ?? 'Could not offset this entity.')
      return body
    }
    async function run(work) {
      if(busy) return
      busy=true
      const version=ticket
      for(const name of ['close','reload','review']) find(name).disabled=true
      try { await work() }
      catch(error) {
        if(dialog.open && version===ticket) status.textContent=error.message
      } finally {
        busy=false
        for(const name of ['close','reload','review']) find(name).disabled=false
      }
    }
    find('close').onclick=()=>dialog.close()
    dialog.oncancel=event=>{if(busy) event.preventDefault()}
    dialog.onclose=()=>{invalidate();trigger.focus()}
    form.oninput=invalidate
    svg.onclick=event=>{
      const matrix=svg.getScreenCTM()
      if(busy||!matrix||!svg.childElementCount) return
      const point=new DOMPoint(event.clientX,event.clientY).matrixTransform(matrix.inverse())
      fields.sideX.value=point.x/scale
      fields.sideY.value=-point.y/scale
      invalidate()
    }
    find('reload').onclick=()=>run(async()=>{
      const previousScale=scale
      await host.reload()
      if(!dialog.open) return
      if(host.prefix()!==prefix) {dialog.close();return}
      const previousLayer=fields.layer.value
      refresh(fields.source.value,fields.layer.value)
      if(previousScale!==scale) {
        for(const field of [fields.distance,fields.sideX,fields.sideY]) {
          if(Number.isFinite(field.valueAsNumber)) field.value=field.valueAsNumber*previousScale/scale
        }
      }
      status.textContent=previousLayer && fields.layer.value!==previousLayer
        ? 'Sketch reloaded. The selected target layer is unavailable. Choose a layer before previewing.'
        : 'Sketch reloaded. Preview again to apply.'
    })
    form.onsubmit=event=>{
      event.preventDefault()
      invalidate()
      const request={source:fields.source.value,id:fields.id.value,distance:fields.distance.valueAsNumber,
        side:[fields.sideX.valueAsNumber,fields.sideY.valueAsNumber],...(fields.layer.value!==sourceLayer?{layer:fields.layer.value}:{})}
      const version=ticket
      run(async()=>{
        const {plan}=await post('preview',request)
        if(!dialog.open||version!==ticket) return
        paint(plan)
        review=request
        apply.disabled=false
        status.textContent='Preview ready. The offset is an independent copy.'
      })
    }
    apply.onclick=()=>run(async()=>{
      if(!review) return
      const pending=review
      apply.disabled=true
      await post('apply',pending)
      await host.reload()
      entityId=pending.id
      refreshPanels()
      draw()
      if(dialog.open) dialog.close()
      host.notify('Offset copy saved.')
    })
    fields.id.value=idFor('offset',sketch().entities)
    fields.distance.value=fields.distance.defaultValue
    fields.sideX.value=fields.sideY.value=''
    const available=offsetSources()
    refresh(entityId ?? (available.length===1 ? available[0].id : ''),sourceLayer)
    dialog.showModal()
    fields.source.focus()
  }

  function windowDialog() {
    return `<dialog id="cad-window-dialog" aria-labelledby="cad-window-heading">
      <header class="cad-panel-title"><h2 id="cad-window-heading">Window selection</h2><button type="button" data-window-close>Close</button></header>
      <form data-window-form>
        <label>Selection mode<select name="mode"><option value="enclosed">Enclosed</option><option value="crossing">Crossing</option></select></label>
        <fieldset class="cad-pair"><legend>Window corners <span data-window-unit></span></legend>
          <label>First X<input name="x1" type="number" step="any" required></label>
          <label>First Y<input name="y1" type="number" step="any" required></label>
          <label>Second X<input name="x2" type="number" step="any" required></label>
          <label>Second Y<input name="y2" type="number" step="any" required></label>
        </fieldset>
        <button type="button" data-window-read>Read selection</button>
        <fieldset class="cad-pair"><legend>Move the selection</legend>
          <label>Move X<input name="dx" type="number" step="any" value="0" required></label>
          <label>Move Y<input name="dy" type="number" step="any" value="0" required></label>
        </fieldset>
        <div class="cad-form-actions">
          <button type="submit">Preview move</button>
          <button type="button" data-window-apply disabled>Apply move</button>
          <button type="button" data-window-reload>Reload sketch</button>
        </div>
      </form>
      <svg role="img" aria-label="Drafting preview. Drag here or enter window coordinates." data-window-drawing></svg>
      <p role="status" data-window-status></p>
      <ul aria-label="Selected entity IDs" tabindex="0" data-window-hits hidden></ul>
    </dialog>`
  }

  function openWindow(trigger) {
    const dialog=$('#cad-window-dialog'), form=dialog.querySelector('form'), fields=form.elements
    const find=name=>dialog.querySelector('[data-window-'+name+']')
    const drawing=find('drawing'), status=find('status'), apply=find('apply'), hits=find('hits')
    const prefix=host.prefix()
    const dimensions=[fields.x1,fields.y1,fields.x2,fields.y2,fields.dx,fields.dy]
    let revision=state().revision, scale=unitScale(), busy=false, review=null, dragId=null
    const selection=()=>({mode:fields.mode.value,
      corners:[[fields.x1.valueAsNumber,fields.y1.valueAsNumber],[fields.x2.valueAsNumber,fields.y2.valueAsNumber]]})
    function paint(result,plan) {
      const current=sketch()
      if(!current) {drawing.replaceChildren();return}
      let [x,y,w,h]=current.view_box_mm
      if(plan) {
        const [dx,dy]=plan.delta_mm
        x+=Math.min(0,dx);y+=Math.min(0,-dy)
        w+=Math.abs(dx);h+=Math.abs(dy)
      }
      drawing.setAttribute('viewBox',`${x} ${y} ${w} ${h}`)
      const picked=new Map((result?.entities ?? []).map(entity=>[entity.id,entity.locked]))
      const visible=new Set(current.layers.filter(layer=>layer.visible).map(layer=>layer.id))
      const shape=(geometry,color,style='')=>svgShape(geometry,`stroke="${color}" stroke-width="1.5" vector-effect="non-scaling-stroke" ${style}`)
      drawing.innerHTML=`<g fill="none" transform="scale(1 -1)">
        ${current.resolved.filter(entity=>visible.has(entity.layer)).map(entity=>{
          const color=picked.has(entity.id) ? (picked.get(entity.id) ? '#df7546' : '#399be7') : 'currentColor'
          return shape(entity.geometry,color)
        }).join('')}
        <rect data-window-rectangle fill="#399be7" fill-opacity=".13" stroke="#399be7" vector-effect="non-scaling-stroke"/>
        ${(plan?.after ?? []).map(entity=>shape(entity.geometry_mm,'#399be7','stroke-dasharray="4 3"')).join('')}
      </g>`
      paintWindow()
    }
    function paintWindow() {
      const rectangle=drawing.querySelector('[data-window-rectangle]')
      const bounds=selection().corners.flat().map(number=>number*scale)
      if(!rectangle || !bounds.every(Number.isFinite)) return
      const [a,b,c,d]=bounds
      rectangle.setAttribute('x',Math.min(a,c))
      rectangle.setAttribute('y',Math.min(b,d))
      rectangle.setAttribute('width',Math.abs(a-c))
      rectangle.setAttribute('height',Math.abs(b-d))
    }
    function invalidate() {
      review=null
      apply.disabled=true
      hits.hidden=true
      status.textContent=''
      paint()
    }
    function showSelection(result,plan) {
      paint(result,plan)
      hits.replaceChildren(...result.entities.map(entity=>{
        const row=document.createElement('li')
        row.textContent=entity.locked ? `${entity.id} (locked)` : entity.id
        return row
      }))
      hits.hidden=!result.entities.length
      const count=result.entities.length
      status.textContent=plan ? `Preview ready. Move ${count} selected entities.`
        : `${count} selected${result.entities.some(entity=>entity.locked)?'. Locked entities prevent a move.':'.'}`
    }
    async function work(run) {
      if(busy) return
      busy=true
      const controls=[...form.querySelectorAll('input,select,button'),find('close')]
      for(const control of controls) control.disabled=true
      try {
        if(host.prefix()!==prefix || !host.visible()) throw Error('Open Window selection in the current sketch.')
        await run()
      } catch(error) {
        review=null
        status.textContent=error.message
      } finally {
        busy=false
        for(const control of controls) control.disabled=false
        apply.disabled=!review
      }
    }
    async function send(action,request) {
      const response=await fetch(prefix+'/'+action,{method:'POST',headers:{'Content-Type':'application/json'},
        body:JSON.stringify({revision,request})})
      const result=await response.json()
      if(!response.ok) throw Error(result.error ?? 'Window operation failed.')
      return result
    }
    function read() {
      if(busy || !dimensions.slice(0,4).every(field=>field.reportValidity())) return
      invalidate()
      work(async()=>{
        const result=await send('read-sketch-window',selection())
        if(dialog.open && host.prefix()===prefix) showSelection(result.selection)
      })
    }
    form.oninput=invalidate
    find('close').onclick=()=>dialog.close()
    dialog.oncancel=event=>{if(busy) event.preventDefault()}
    dialog.onclose=()=>{review=null;dragId=null;trigger.focus()}
    find('read').onclick=read
    find('reload').onclick=()=>work(async()=>{
      const oldScale=scale
      await host.reload()
      if(host.prefix()!==prefix || !host.visible()) { dialog.close();return }
      revision=state().revision
      scale=unitScale()
      find('unit').textContent=`(${unit()})`
      for(const field of dimensions) {
        if(Number.isFinite(field.valueAsNumber)) field.value=field.valueAsNumber*oldScale/scale
      }
      invalidate()
      status.textContent='Sketch reloaded. Read or preview the selection again.'
    })
    form.onsubmit=event=>{
      event.preventDefault()
      if(busy) return
      invalidate()
      const request={selection:selection(),delta:[fields.dx.valueAsNumber,fields.dy.valueAsNumber]}
      work(async()=>{
        const {plan}=await send('preview-sketch-window-move',request)
        if(!dialog.open || host.prefix()!==prefix) return
        review=request
        showSelection(plan.selection,plan)
      })
    }
    apply.onclick=()=>work(async()=>{
      if(!review) return
      const request=review
      review=null
      await send('apply-sketch-window-move',request)
      await host.reload()
      if(dialog.open) dialog.close()
      if(host.prefix()!==prefix) return
      refreshPanels();draw()
      host.notify('Selection moved.')
    })
    function point(event) {
      const matrix=drawing.getScreenCTM()
      if(!matrix) return null
      const p=new DOMPoint(event.clientX,event.clientY).matrixTransform(matrix.inverse())
      return [p.x/scale,-p.y/scale]
    }
    drawing.onpointerdown=event=>{
      if(busy || event.button!==0 || dragId!==null) return
      invalidate()
      const coordinates=point(event)
      if(!coordinates) return
      const [x,y]=coordinates
      fields.x1.value=fields.x2.value=x
      fields.y1.value=fields.y2.value=y
      dragId=event.pointerId
      drawing.setPointerCapture(dragId)
      paintWindow()
    }
    drawing.onpointermove=event=>{
      if(event.pointerId!==dragId) return
      const coordinates=point(event)
      if(coordinates) {
        fields.x2.value=coordinates[0]
        fields.y2.value=coordinates[1]
        paintWindow()
      }
    }
    drawing.onpointerup=event=>{
      if(event.pointerId!==dragId) return
      drawing.onpointermove(event)
      dragId=null
      read()
    }
    drawing.onpointercancel=()=>{dragId=null}
    form.reset()
    find('unit').textContent=`(${unit()})`
    invalidate()
    dialog.showModal()
    fields.mode.focus()
  }

  function boundaryDialog() {
    return `<dialog id="cad-boundary-dialog" aria-labelledby="cad-boundary-heading">
      <header class="cad-panel-title"><h2 id="cad-boundary-heading">Trim or extend</h2><button type="button" data-boundary-close>Close</button></header>
      <form data-boundary-form>
        <div class="cad-pair">
          <label>Operation<select name="kind"><option value="trim">Trim</option><option value="extend">Extend</option></select></label>
          <label>Source line<select name="source" required></select></label>
        </div>
        <fieldset class="cad-boundaries"><legend>Boundary lines</legend><div data-boundary-lines></div></fieldset>
        <fieldset class="cad-pair"><legend>Pick point <span data-boundary-unit></span></legend>
          <label>Pick X<input type="number" name="x" step="any" required></label>
          <label>Pick Y<input type="number" name="y" step="any" required></label>
        </fieldset>
        <p class="muted" data-boundary-hint></p>
        <div class="cad-form-actions">
          <button type="submit" data-boundary-preview>Preview edit</button>
          <button type="button" data-boundary-apply disabled>Apply edit</button>
          <button type="button" data-boundary-reload>Reload sketch</button>
        </div>
      </form>
      <svg role="img" aria-label="Selected lines and boundary preview" data-boundary-drawing></svg>
      <p role="status" data-boundary-status></p>
    </dialog>`
  }

  function openBoundary(trigger) {
    const dialog=$('#cad-boundary-dialog'), form=dialog.querySelector('form'), fields=form.elements
    const find=name=>dialog.querySelector('[data-boundary-'+name+']')
    const drawing=find('drawing'), list=find('lines'), status=find('status'), apply=find('apply')
    const prefix=host.prefix()
    let revision, scale, lines, review, busy=false
    const selected=()=>[...list.querySelectorAll('input:checked')].map(input=>input.value)
    const sourceLine=()=>lines.find(line=>line.id===fields.source.value)?.geometry
    function paint(plan) {
      const source=sourceLine()
      if(!source) { drawing.replaceChildren(); return }
      const edges=selected().map(id=>lines.find(line=>line.id===id).geometry)
      const pieces=plan?.pieces_mm ?? []
      const shapes=[source,...edges,...pieces,...(plan ? [plan.affected_mm] : [])]
      const points=shapes.flatMap(line=>[line.from,line.to])
      const minX=Math.min(...points.map(([x])=>x)), maxX=Math.max(...points.map(([x])=>x))
      const minY=Math.min(...points.map(([,y])=>y)), maxY=Math.max(...points.map(([,y])=>y))
      const pad=Math.max(maxX-minX,maxY-minY)*.15
      drawing.setAttribute('viewBox',`${minX-pad} ${-maxY-pad} ${maxX-minX+2*pad} ${maxY-minY+2*pad}`)
      const stroke=(line,style)=>svgShape({...line,kind:'line'},`vector-effect="non-scaling-stroke" stroke-width="2" ${style}`)
      drawing.innerHTML=`<g fill="none" transform="scale(1 -1)">
        ${edges.map(line=>stroke(line,'stroke="currentColor" opacity=".55"')).join('')}
        ${stroke(source,'stroke="currentColor"')}
        ${pieces.map(line=>stroke(line,'stroke="#399be7"')).join('')}
        ${plan ? stroke(plan.affected_mm,plan.kind==='trim'?'stroke="#df7546" stroke-dasharray="4 3"':'stroke="#399be7" stroke-dasharray="4 3"') : ''}
      </g>`
    }
    function populateBoundaries(ids) {
      list.replaceChildren(...lines.filter(line=>line.id!==fields.source.value).map(line=>{
        const label=document.createElement('label')
        const input=document.createElement('input')
        Object.assign(input,{type:'checkbox',value:line.id,checked:ids.includes(line.id)})
        label.append(input,document.createTextNode(line.id))
        return label
      }))
    }
    function invalidate() {
      review=null
      apply.disabled=true
      status.textContent=''
      find('hint').textContent=fields.kind.value==='trim'
        ? 'Enter coordinates or click the part of the source to remove.'
        : 'Enter coordinates or click toward the end to extend.'
      paint()
    }
    function refresh(source, ids) {
      const followers=new Set(sketch()?.parallel_constraints?.map(item=>item.follower))
      lines=cornerLines().filter(line=>!followers.has(line.id))
      fields.source.replaceChildren(new Option('Choose a line',''),...lines.map(line=>new Option(line.id,line.id)))
      fields.source.value=lines.some(line=>line.id===source) ? source : ''
      populateBoundaries(ids)
      revision=state().revision
      scale=unitScale()
      find('unit').textContent=`(${unit()})`
      invalidate()
    }
    async function work(run) {
      if(busy) return
      busy=true
      const controls=[...form.querySelectorAll('input, select, button'),find('close')]
      for(const control of controls) control.disabled=true
      try {
        if(host.prefix()!==prefix || !host.visible()) throw Error('Open Trim or extend in the current sketch.')
        await run()
      } catch(error) {
        review=null
        status.textContent=error.message
      } finally {
        busy=false
        for(const control of controls) control.disabled=false
        apply.disabled=!review
      }
    }
    async function send(action,request) {
      const result=await fetch(prefix+'/'+action+'-sketch-boundary',{
        method:'POST',headers:{'Content-Type':'application/json'},
        body:JSON.stringify({revision,request})
      })
      const payload=await result.json()
      if(!result.ok) throw Error(payload.error ?? 'Boundary edit failed.')
      return payload
    }
    find('close').onclick=()=>dialog.close()
    dialog.oncancel=event=>{if(busy) event.preventDefault()}
    dialog.onclose=()=>{review=null;trigger.focus()}
    form.oninput=event=>{
      if(event.target===fields.source) populateBoundaries(selected())
      invalidate()
    }
    drawing.onclick=event=>{
      const source=sourceLine(), matrix=drawing.getScreenCTM()
      if(busy || !source || !matrix) return
      const point=new DOMPoint(event.clientX,event.clientY).matrixTransform(matrix.inverse())
      const dx=source.to[0]-source.from[0], dy=source.to[1]-source.from[1]
      const t=((point.x-source.from[0])*dx+(-point.y-source.from[1])*dy)/(dx*dx+dy*dy)
      const x=source.from[0]+t*dx, y=source.from[1]+t*dy
      if(Math.hypot(point.x-x,-point.y-y)*Math.hypot(matrix.a,matrix.b)>12) {
        status.textContent='Click closer to the source line, or enter the pick coordinates.'
        return
      }
      fields.x.value=x/scale
      fields.y.value=y/scale
      invalidate()
    }
    find('reload').onclick=()=>work(async()=>{
      const oldScale=scale, source=fields.source.value, ids=selected()
      await host.reload()
      if(host.prefix()!==prefix || !host.visible()) { dialog.close(); return }
      refresh(source,ids)
      for(const field of [fields.x,fields.y]) {
        if(Number.isFinite(field.valueAsNumber)) field.value=field.valueAsNumber*oldScale/scale
      }
      status.textContent=ids.length===selected().length
        ? 'Sketch reloaded. Preview again to apply.'
        : 'Some selected boundary lines are unavailable. Review the selection and preview again.'
    })
    form.onsubmit=event=>{
      event.preventDefault()
      if(busy) return
      invalidate()
      const request={kind:fields.kind.value,source:fields.source.value,boundaries:selected(),
        pick:[fields.x.valueAsNumber,fields.y.valueAsNumber]}
      work(async()=>{
        const {plan}=await send('preview',request)
        if(!dialog.open || host.prefix()!==prefix) return
        review=request
        paint(plan)
        const distance=Math.hypot(...plan.affected_mm.to.map((value,i)=>value-plan.affected_mm.from[i]))
        const change=plan.kind==='trim' ? 'Remove' : 'Add'
        status.textContent=`${change} ${displayNumber(distance/scale)} ${unit()}. Result: ${plan.pieces_mm.map(piece=>piece.id).join(', ')}.`
      })
    }
    apply.onclick=()=>work(async()=>{
      if(!review) return
      const request=review
      review=null
      await send('apply',request)
      await host.reload()
      if(dialog.open) dialog.close()
      if(host.prefix()!==prefix) return
      entityId=request.source
      refreshPanels()
      draw()
      host.notify('Boundary edit saved.')
    })
    form.reset()
    refresh(entityId ?? '',[])
    dialog.showModal()
    fields.source.focus()
  }

  function cornerDialog() {
    return `<dialog id="cad-corner-dialog" aria-labelledby="cad-corner-heading">
      <header class="cad-panel-title"><h2 id="cad-corner-heading">Treat corner</h2><button type="button" data-corner-close>Close</button></header>
      <p data-corner-unit></p>
      <form data-corner-form>
        <label>First line<select name="first" required></select></label>
        <label>Second line<select name="second" required></select></label>
        <label>Treatment<select name="kind"><option value="fillet">Fillet</option><option value="chamfer">Chamfer</option></select></label>
        <label>New entity ID<input name="id" maxlength="48" required></label>
        <label data-corner-radius>Radius<input type="number" name="radius" step="any" min="0" value="5" required></label>
        <label data-corner-first hidden>First distance<input type="number" name="firstDistance" step="any" min="0" value="5" disabled required></label>
        <label data-corner-second hidden>Second distance<input type="number" name="secondDistance" step="any" min="0" value="5" disabled required></label>
        <div class="cad-form-actions">
          <button type="submit">Preview corner</button>
          <button type="button" data-corner-apply disabled>Apply corner</button>
        </div>
      </form>
      <svg role="img" aria-label="Corner preview" data-corner-preview hidden></svg>
      <p role="status" data-corner-status></p>
      <button type="button" data-corner-reload>Reload sketch</button>
    </dialog>`
  }

  function cornerLines() {
    const current=sketch()
    if (!current) return []
    const available = new Set(current.layers.filter(layer=>layer.visible && !layer.locked).map(layer=>layer.id))
    return current.entities.filter(entity=>{
      const {kind,from,to}=entity.geometry
      const literal = value => Array.isArray(value) && value.every(number=>typeof number==='number')
      return kind==='line' && available.has(entity.layer) && literal(from) && literal(to)
    })
  }

  function openCorner(trigger) {
    const dialog = $('#cad-corner-dialog')
    const form = dialog.querySelector('[data-corner-form]'), fields = form.elements
    const button = selector => dialog.querySelector('[data-corner-'+selector+']')
    const svg = button('preview'), status = button('status')
    const apply = button('apply')
    let revision, review, ticket=0, inFlight=false
    function refreshLines(a, b) {
      const lines = cornerLines()
      for (const select of [fields.first,fields.second]) {
        select.replaceChildren(new Option('Choose a line',''),...lines.map(line=>new Option(line.id,line.id)))
      }
      fields.first.value=lines.some(line=>line.id===a) ? a : ''
      fields.second.value=lines.some(line=>line.id===b) ? b : ''
      button('unit').textContent=`Dimensions in ${unit()}.`
      revision=state().revision
    }
    function invalidate() {
      ticket++
      review=null
      apply.disabled=true
      svg.setAttribute('hidden','')
    }
    function syncTreatment() {
      const chamfer=fields.kind.value==='chamfer'
      button('radius').hidden=chamfer
      button('first').hidden=button('second').hidden=!chamfer
      fields.radius.disabled=chamfer
      fields.firstDistance.disabled=fields.secondDistance.disabled=!chamfer
      invalidate()
    }
    const post = async (route, request) => {
      const response=await fetch(host.prefix()+'/'+route,{method:'POST',headers:{'Content-Type':'application/json'},
        body:JSON.stringify({revision,request})})
      const receipt=await response.json()
      if(!response.ok) throw Error(receipt.error ?? 'Could not treat this corner.')
      return receipt
    }
    async function run(work) {
      if(inFlight) return
      inFlight=true
      status.textContent=''
      try { await work() } catch(error) { status.textContent=error.message }
      finally { inFlight=false }
    }
    button('close').onclick=()=>dialog.close()
    dialog.onclose=()=>{invalidate();trigger.focus()}
    button('reload').onclick=()=>run(async()=>{
      await host.reload()
      refreshLines(fields.first.value,fields.second.value)
      invalidate()
      status.textContent='Sketch reloaded.'
    })
    form.oninput=invalidate
    fields.kind.onchange=syncTreatment
    form.onsubmit=event=>{
      event.preventDefault()
      invalidate()
      const request={first:fields.first.value,second:fields.second.value,id:fields.id.value,
        treatment:fields.kind.value==='fillet' ? {kind:'fillet',radius:fields.radius.valueAsNumber}
          : {kind:'chamfer',first_distance:fields.firstDistance.valueAsNumber,second_distance:fields.secondDistance.valueAsNumber}}
      const previewTicket=ticket
      run(async()=>{
        const {plan}=await post('preview-sketch-corner',request)
        if(!dialog.open || previewTicket!==ticket) return
        const points=[plan.first.from,plan.first.to,plan.second.from,plan.second.to,plan.corner_mm]
        const xs=points.map(point=>point[0]), ys=points.map(point=>-point[1])
        const x=Math.min(...xs), y=Math.min(...ys), w=Math.max(...xs)-x, h=Math.max(...ys)-y
        const pad=Math.max(w,h)*.08
        svg.setAttribute('viewBox',`${x-pad} ${y-pad} ${w+2*pad} ${h+2*pad}`)
        const base='fill="none" vector-effect="non-scaling-stroke" stroke-width="2"'
        const lines=[plan.first,plan.second].map(line=>svgShape({kind:'line',from:line.from,to:line.to},base+' stroke="currentColor"'))
        svg.innerHTML=`<g transform="scale(1 -1)">${lines.join('')}${svgShape(plan.connector,base+' stroke="#399be7"')}</g>`
        svg.removeAttribute('hidden')
        review=request
        apply.disabled=false
        status.textContent='Preview ready.'
      })
    }
    apply.onclick=()=>run(async()=>{
      if(!review) return
      const added=review.id
      await post('apply-sketch-corner',review)
      await host.reload()
      entityId=added
      refreshPanels()
      draw()
      dialog.close()
      host.notify('Corner saved.')
    })
    const available=cornerLines()
    const other=available.filter(line=>line.id!==entityId)
    refreshLines(entityId,other.length===1 ? other[0].id : '')
    fields.id.value=idFor('corner',sketch().entities)
    fields.kind.value='fillet'
    syncTreatment()
    status.textContent=''
    dialog.showModal()
    fields.first.focus()
  }

  function readGeometry(kind, fields) {
    if (kind === 'line') return {kind, from: point(fields, 'from'), to: point(fields, 'to')}
    if (kind === 'rectangle') return {kind, origin: point(fields, 'origin'), width: measure(fields.get('width')), height: measure(fields.get('height'))}
    if (kind === 'circle' || kind === 'arc') return {
      kind, center: point(fields, 'center'), radius: measure(fields.get('radius')),
      ...(kind === 'arc' ? {start_angle:Number(fields.get('startAngle')),sweep_angle:Number(fields.get('sweepAngle'))} : {}),
    }
    throw Error('Choose a sketch entity type.')
  }

  async function click(event) {
    const control = event.target.closest('[data-cad-action]')
    if (!control || !host.visible()) return
    const action = control.dataset.cadAction, id = control.dataset.id
    if (action === 'tool') return chooseTool(control.dataset.tool)
    if (action === 'fit') return fit()
    if (action === 'corner') return openCorner(control)
    if (action === 'construct-arc') return DraftArcs.open(control,layerId,idFor('arc',sketch().entities))
    if (action === 'offset') return openOffset(control)
    if (action === 'boundary') return openBoundary(control)
    if (action === 'window') return openWindow(control)
    if (action === 'layer-states') return DraftLayerStates.open(control)
    if (action === 'zoom-in' || action === 'zoom-out') return zoom(action === 'zoom-in' ? 0.8 : 1.25)
    if (action === 'export') return exportSvg()
    if (action === 'layer') { layerId = id; selectedLayer = null; first = null }
    else if (action === 'new-layer') layerEditor = !layerEditor
    else if (action === 'new-dimension') dimensionEditor = !dimensionEditor
    else if (action === 'new-entity') { entityId = null; entityEditor = !entityEditor }
    else if (action === 'visibility') {
      const layer = sketch().layers.find(item => item.id === id)
      if (layer) await commit(operation('set_layer', {id, visible: !layer.visible}))
    } else if (action === 'clear-parallel') {
      const form = control.closest('form')
      await commit(operation('clear_parallel',{follower:form.dataset.id}),Number(form.dataset.revision))
    } else if (action === 'remove') {
      await commit(operation('remove', {id, kind: control.dataset.kind}))
    } else if (action === 'discard') pending = null
    else if (action === 'review' && pending) {
      try {
        await host.reload()
        pending.review = state().revision
      } catch (error) { host.notify(error.message) }
    } else if (action === 'retry' && pending?.review === state().revision) {
      await commit(pending.edit, pending.review)
    }
    refreshPanels()
    draw()
  }

  async function change(event) {
    if (!host.visible()) return
    const selected = event.target.dataset.cadSelect
    if (event.target.id === 'cad-object-snaps') {
      snapsOn = event.target.checked
      cursor = null
      return paintCursor()
    }
    if (selected === 'entity') { entityId = event.target.value || null; entityEditor = false }
    else if (selected === 'kind') newKind = event.target.value
    else if (selected === 'unit') {
      await commit(operation('set_unit', {unit: event.target.value}))
      return
    } else return
    refreshPanels()
    draw()
  }

  function chooseTool(id) {
    tool = id
    first = null
    cursor = null
    $('#cad-board').dataset.tool = id
    for (const button of $('#cad-tools').querySelectorAll('button')) button.setAttribute('aria-pressed', String(button.dataset.tool === id))
    paintCursor()
  }

  function arcPath(arc) {
    const point=degrees=>{
      const angle=degrees*Math.PI/180
      return [arc.center[0]+arc.radius*Math.cos(angle),arc.center[1]+arc.radius*Math.sin(angle)].join(' ')
    }
    const end=arc.start_angle+arc.sweep_angle
    return `M ${point(arc.start_angle)} A ${arc.radius} ${arc.radius} 0 ${Number(arc.sweep_angle>180)} 1 ${point(end)}`
  }

  function svgShape(geometry, attrs) {
    if (geometry.kind === 'arc') return `<path ${attrs} fill="none" d="${arcPath(geometry.arc)}"/>`
    if (geometry.kind === 'line') return `<line ${attrs} x1="${geometry.from[0]}" y1="${geometry.from[1]}" x2="${geometry.to[0]}" y2="${geometry.to[1]}"/>`
    if (geometry.kind === 'rectangle') return `<rect ${attrs} x="${geometry.origin[0]}" y="${geometry.origin[1]}" width="${geometry.width}" height="${geometry.height}"/>`
    return `<circle ${attrs} cx="${geometry.center[0]}" cy="${geometry.center[1]}" r="${geometry.radius}"/>`
  }

  function draw() {
    DraftArcs.sync()
    const current = sketch()
    $('#cad-empty').hidden = Boolean(current)
    for (const id of ['#cad-tools', '#cad-controls', '#cad-sheet', '#cad-status']) $(id).hidden = !current
    if (!current) {
      camera = undefined
      return
    }
    $('[data-cad-action=corner]').disabled=cornerLines().length<2
    $('[data-cad-action=construct-arc]').disabled=!current.layers.some(layer=>layer.visible && !layer.locked)
    $('[data-cad-action=offset]').disabled=offsetSources().length===0
    if (!camera) camera = [...current.view_box_mm]
    const layers = new Map(current.layers.map(layer => [layer.id, layer]))
    const chunks = new Map(current.layers.map(layer => [layer.id, []]))
    const details = current.resolved_details ?? []
    const marked = mark => {
      const layer = layers.get(mark.layer)
      if (layer?.visible) chunks.get(layer.id).push(DraftDetails.shapes(mark,layer.color))
    }
    details.filter(mark => mark.kind === 'hatch').forEach(marked)
    for (const entity of current.resolved) {
      const layer = layers.get(entity.layer)
      if (!layer?.visible) continue
      const attrs = `data-entity="${entity.id}" stroke="${layer.color}" vector-effect="non-scaling-stroke" class="cad-entity ${entity.id === entityId ? 'cad-selected' : ''}"`
      chunks.get(layer.id).push(svgShape(entity.geometry, attrs))
    }
    details.filter(mark => mark.kind !== 'hatch').forEach(marked)
    $('#cad-entities').innerHTML = [...chunks.values()].flat().join('')
    updateCamera()
    paintCursor()
  }

  function fit() {
    if (!sketch()) return
    camera = [...sketch().view_box_mm]
    updateCamera()
    paintCursor()
  }

  function zoom(scale, origin) {
    if (!camera) return
    const [x, y, w, h] = camera
    const focus = origin ?? [x + w / 2, y + h / 2]
    const width = w * scale, height = h * scale
    if (Math.max(width, height) < 0.00001 || Math.max(width, height) > 1e9) return
    camera = [focus[0] + (x - focus[0]) * scale, focus[1] + (y - focus[1]) * scale, width, height]
    updateCamera()
    paintCursor()
  }

  function updateCamera() {
    if (!camera) return
    const board = $('#cad-board'), [x, y, w, h] = camera
    board.setAttribute('viewBox', camera.join(' '))
    const unitMm = unitScale()
    const reference = Math.max(w, h) / unitMm / 18
    const power = 10 ** Math.floor(Math.log10(reference))
    const spacing = [1, 2, 5, 10].find(value => value * power >= reference) * power * unitMm
    const grid = $('#cad-grid')
    grid.setAttribute('width', spacing)
    grid.setAttribute('height', spacing)
    grid.firstElementChild.setAttribute('d', `M0 ${spacing} V0 H${spacing}`)
    const fill = $('#cad-grid-fill')
    // Cover the board, including the letterbox area around a fitted view.
    for (const [property, value] of Object.entries({x: x-w*3, y: y-h*3, width: w*7, height: h*7})) fill.setAttribute(property, value)
    $('#cad-axes').innerHTML = `<path d="M${x-w*3} 0 H${x+w*4} M0 ${y-h*3} V${y+h*4}" fill="none" stroke="#94a8ba" vector-effect="non-scaling-stroke"/>`
  }

  function convert(event) {
    const board = $('#cad-board')
    const matrix = board.getScreenCTM()
    if (!matrix) return null
    const point = new DOMPoint(event.clientX, event.clientY).matrixTransform(matrix.inverse())
    const unitMm = unitScale()
    const places = Math.max(0, Math.min(9, Math.ceil(Math.log10(Math.hypot(matrix.a, matrix.b) * unitMm * 10))))
    const round = value => Number((value / unitMm).toFixed(places)) * unitMm
    return {mm: [round(point.x), round(-point.y)], matrix}
  }

  function snapTo(mm, matrix) {
    if (!snapsOn) return null
    const visible = new Set(sketch().layers.filter(layer => layer.visible).map(layer => layer.id))
    const tolerance = 10 / Math.hypot(matrix.a, matrix.b)
    let nearest, best = tolerance
    for (const entity of sketch().resolved) {
      if (!visible.has(entity.layer)) continue
      for (const snap of entity.snaps) {
        const distance = Math.hypot(mm[0] - snap.point[0], mm[1] - snap.point[1])
        if (distance <= best && (!nearest || distance < best)) {
          nearest = {mm: snap.point, snap: {entity: entity.id, feature: snap.feature}}
          best = distance
        }
      }
    }
    return nearest
  }

  function pointerDown(event) {
    if (!host.visible() || !sketch() || event.button !== 1 && event.button !== 2) return
    const point = convert(event)
    if (!point) return
    event.preventDefault()
    pointerId = event.pointerId
    moved = false
    panStart = {camera: [...camera], x: event.clientX, y: event.clientY, scale: Math.hypot(point.matrix.a, point.matrix.b)}
    event.currentTarget.setPointerCapture(pointerId)
  }

  function pointerMove(event) {
    if (!host.visible() || !sketch()) return
    if (event.pointerId === pointerId) {
      const [x, y, w, h] = panStart.camera
      const dx = event.clientX - panStart.x, dy = event.clientY - panStart.y
      moved ||= Math.hypot(dx, dy) > 2
      camera = [x - dx / panStart.scale, y - dy / panStart.scale, w, h]
      return updateCamera()
    }
    const point = convert(event)
    if (!point) return
    cursor = snapTo(point.mm, point.matrix) ?? point
    paintCursor()
  }

  function releasePan() {
    pointerId = panStart = undefined
  }

  async function pointerUp(event) {
    if (event.pointerId === pointerId) {
      releasePan()
      if (moved) paintCursor()
      return
    }
    if (event.button !== 0 || !host.visible() || saving || !sketch()) return
    const point = convert(event)
    if (!point) return
    cursor = snapTo(point.mm, point.matrix) ?? point
    if (tool === 'select') {
      entityId = event.target.closest('[data-entity]')?.dataset.entity ?? cursor.snap?.entity ?? null
      if (entityId) layerId = sketch().entities.find(entity => entity.id === entityId)?.layer ?? layerId
      entityEditor = false
      refreshPanels()
      return draw()
    }
    const layer = sketch().layers.find(item => item.id === layerId)
    if (layer?.locked || !layer?.visible) return host.notify('Choose a visible, unlocked sketch layer.')
    if (!first) {
      first = {...cursor, revision: state().revision}
      return paintCursor()
    }
    const shape = drawGeometry(first, cursor)
    if (!shape) return host.notify(tool === 'rectangle' ? 'Choose a point above and to the right of the first corner.' : 'Choose a point farther from the anchor.')
    const id = idFor(tool, sketch().entities)
    if (await commit(operation('add_entity', {id, layer: layerId, geometry: shape}), first.revision)) {
      entityId = id
      first = null
      refreshPanels()
      fit()
      draw()
    } else first = null
  }

  function wheel(event) {
    if (!host.visible() || !camera || !sketch()) return
    event.preventDefault()
    const point = convert(event)
    if (point) zoom(event.deltaY < 0 ? 0.9 : 1.1, [point.mm[0], -point.mm[1]])
  }

  function drawGeometry(start, end) {
    const scale = unitScale()
    const literal = mm => mm.map(value => value / scale)
    const a = start.snap || literal(start.mm), b = end.snap || literal(end.mm)
    const dx = end.mm[0] - start.mm[0], dy = end.mm[1] - start.mm[1]
    if (tool === 'rectangle' && dx > 0 && dy > 0) return {kind: tool, origin: a, width: dx / scale, height: dy / scale}
    const radius = Math.hypot(dx, dy)
    if (radius <= 0) return null
    if (tool === 'line') return {kind: tool, from: a, to: b}
    if (tool === 'circle') return {kind: tool, center: a, radius: radius / scale}
    return null
  }

  function paintCursor() {
    if (!sketch()) return
    const output = $('#cad-coordinates')
    output.textContent = cursor ? `${cursor.mm.map(n => displayNumber(n / unitScale())).join(', ')} ${unit()}${cursor.snap ? ' · ' + cursor.snap.entity + '.' + cursor.snap.feature : ''}` : unit()
    $('#cad-instruction').textContent = instructions[tool]
    const preview = $('#cad-preview')
    if (!cursor || !camera) { preview.innerHTML = ''; return }
    const matrix = $('#cad-board').getScreenCTM()
    const screen = matrix ? Math.hypot(matrix.a, matrix.b) : 1
    const [x, y] = cursor.mm
    const mark = cursor.snap ? `<circle cx="${x}" cy="${y}" r="${5 / screen}" class="cad-snap-mark" vector-effect="non-scaling-stroke"/>` : ''
    const geometry = first && drawGeometry(first, cursor)
    if (!geometry) {
      preview.innerHTML = mark
      return
    }
    const mm = value => typeof value === 'number' ? value * unitScale() : value
    const points = {
      line: {kind: 'line', from: first.mm, to: cursor.mm},
      rectangle: {kind: 'rectangle', origin: first.mm, width: mm(geometry.width), height: mm(geometry.height)},
      circle: {kind: 'circle', center: first.mm, radius: mm(geometry.radius)},
    }
    preview.innerHTML = svgShape(points[geometry.kind], 'class="cad-ghost" vector-effect="non-scaling-stroke"') + mark
  }

  async function exportSvg() {
    if (exportWorking) return
    exportWorking = true
    refreshPanels()
    try {
      const revision = state().revision
      const response = await fetch(host.prefix() + '/sketch.svg?revision=' + revision)
      if (!response.ok) {
        const body = await response.json()
        throw Error(body.error || 'Could not export the sketch.')
      }
      const filename = response.headers.get('Content-Disposition')?.match(/filename="([^"]+)"/)?.[1] ?? 'drawing-sketch.svg'
      const blob = await response.blob()
      if (await host.isCurrent(revision)) host.download(blob, filename)
    } catch (error) { host.notify(error.message) }
    finally { exportWorking = false; refreshPanels() }
  }

  return {arcPath,markup, mount, active, selectView, panels, draw}
})()
