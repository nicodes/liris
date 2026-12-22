// Graph cards and their editor operate on the saved Sculpt material.
const SculptMaterials = (() => {
  const $ = selector => document.querySelector(selector)
  const color = (value, label) => [label, value, 'color']
  const range = (label, value, min = 0, max = 1, step = 'any') => [label, value, 'number', min, max, step]
  const library = {
    value:['Scalar value', {value:range('Value',0.5)}],
    color:['Color', {color:color('#2f6c72','Color')}],
    gradient:['Linear gradient',{axis:['Direction','horizontal','select',['horizontal','vertical']]}],
    random:['Random pixels',{limit:range('Maximum',1)}],
    noise:['Noise', {scale:range('Frequency',8,1,128,1),octaves:range('Octaves',3,1,6,1),persistence:range('Persistence',0.5),salt:range('Seed offset',0,0,4294967295,1)}],
    checker:['Checker', {cells:range('Checks per pair',6,1,128,1),low:range('Dark value',0.1),high:range('Light value',0.9)}],
    levels:['Levels', {input_low:range('Input low',0),input_high:range('Input high',1),output_low:range('Output low',0),output_high:range('Output high',1),gamma:range('Gamma',1,0.1,10)}],
    invert:['Invert', {}],
    multiply:['Multiply', {}],
    mix:['Mix', {space:['Signal type','scalar','select',['scalar','color']],amount:range('Amount',0.5)}],
    ramp:['Color ramp', {low:color('#20333d','Low color'),high:color('#87b6a4','High color'),method:['Ramp method','linear','select',['linear','sbs']]}],
    normal:['Height to normal', {strength:range('Strength',0.12,0,16),method:['Gradient method','central','select',['central','sbs']]}],
  }
  const outputs = {
    'base-color':['Base color','color'],height:['Height','scalar'],normal:['Normal','normal'],
    roughness:['Roughness','scalar'],metallic:['Metallic','scalar'],
  }
  const html = value => String(value).replace(/[&<>"']/g, char => ({
    '&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;',
  })[char])
  const opt = (value,label,selected) => `<option value="${html(value)}" ${value === selected ? 'selected' : ''}>${html(label)}</option>`
  const nodeName = id => graph()?.nodes.find(node => node.id === id)?.label ?? id
  const state = () => host.snapshot()
  const graph = () => state()?.material_graph
  let host, dialog, selection, wire, pending, saving = false, shownRevision, shownPrefix
  let preview = 'surface', channel = 'base-color', mesh = 'sphere', yaw = 36, pitch = 24, mapSize = 256, depth = 8
  let request, imageUrl, previewTimer, downloadBusy = false, gesture, resizeObserver
  let paintedRevision, paintedPreview, controlPreset = ''
  const cards = () => $('#material-cards')
  const inspect = () => $('#material-inspector')
  const labelFor = kind => library[kind][0]

  function markup() {
    return `<dialog id="material-dialog" aria-labelledby="material-title">
      <div class="material-shell">
        <header class="material-heading">
          <h2 id="material-title">Material graph</h2>
          <div>
            <button type="button" id="material-export-sbs" hidden>Export SBS</button>
            <button type="button" data-material-action="undo" aria-label="Undo material edit">Undo</button>
            <button type="button" data-material-action="redo" aria-label="Redo material edit">Redo</button>
            <button type="button" data-material-action="close">Close</button>
          </div>
        </header>
        <div id="material-review" hidden></div>
        <div id="material-empty" hidden>
          <h3>Create a material</h3>
          <button type="button" data-material-action="create-slate">Start with slate</button>
          <button type="button" data-material-action="create-sbs">Start with mineral glaze</button>
          <button type="button" data-material-action="create-empty">Empty graph</button>
          <button type="button" id="material-import-sbs">Import SBS</button>
          <input type="file" id="material-sbs-file" accept=".sbs,application/xml" hidden>
        </div>
        <div class="material-body" id="material-body" hidden>
          <section class="material-workbench" aria-label="Node graph">
            <form id="material-settings" class="material-settings"></form>
            <div class="material-tool-row">
              <label class="material-sr" for="material-kind">Node type</label>
              <select id="material-kind">${Object.entries(library).map(([kind,[label]]) => opt(kind,label)).join('')}</select>
              <button type="button" data-material-action="add-node">Add node</button>
              <button type="button" data-material-action="arrange">Arrange nodes</button>
              <button type="button" data-material-action="layout" aria-haspopup="dialog">Lay out selected…</button>
              <button type="button" data-material-action="duplicate" aria-haspopup="dialog">Duplicate nodes…</button>
              <button type="button" data-material-action="transfer" aria-haspopup="dialog">Transfer nodes…</button>
              <span id="material-wire-status" role="status"></span>
            </div>
            <div class="material-canvas" id="material-canvas" aria-label="Graph board">
              <div id="material-cards"><canvas id="material-wires" aria-hidden="true"></canvas><div id="material-nodes"></div><div id="material-comment-cards"></div></div>
            </div>
            ${MaterialComments.markup()}
            <section id="material-inspector" class="material-inspector" aria-label="Node inspector"></section>
          </section>
          <section class="material-preview" aria-label="Material preview">
            <div class="material-preview-bar" role="group" aria-label="Preview mode">
              <button type="button" data-material-action="map">2D map</button>
              <button type="button" data-material-action="surface">3D surface</button>
              <button type="button" data-material-action="node-map">Selected node</button>
            </div>
            <div id="material-preview-frame" class="material-image">
              <img id="material-image" alt="" draggable="false" hidden>
              <p id="material-preview-status" role="status"></p>
            </div>
            <div id="material-preview-options"></div>
            <details id="material-controls"><summary>Exposed controls</summary><div id="material-control-options"></div><div id="material-presets"></div></details>
            <section id="material-outputs" class="material-outputs" aria-label="Material outputs"></section>
            <details id="material-apply-box"><summary>Apply to mesh</summary><div id="material-apply-controls"></div></details>
          </section>
        </div>
        <p id="material-status" class="material-status" role="status"></p>
      </div>
    </dialog>${MaterialSbs.markup()}${MaterialLayout.markup()}${MaterialDuplicate.markup()}${MaterialTransfer.markup()}`
  }

  function mount(context) {
    host = context
    dialog = $('#material-dialog')
    MaterialSbs.mount(context)
    MaterialLayout.mount(context)
    MaterialDuplicate.mount(context)
    MaterialTransfer.mount(context)
    MaterialComments.mount({...context,busy:()=>saving})
    for (const button of document.querySelectorAll('[data-open-material-graph]')) button.addEventListener('click',open)
    dialog.addEventListener('click',click)
    dialog.addEventListener('submit',event=>{if(event.target.id!=='material-comment-form')submit(event)})
    dialog.addEventListener('change',change)
    dialog.addEventListener('input',event => {
      if (event.target.matches('#material-yaw, #material-pitch')) {
        yaw = Number($('#material-yaw').value)
        pitch = Number($('#material-pitch').value)
        schedulePreview()
      }
    })
    dialog.addEventListener('close',releasePreview)
    dialog.addEventListener('close',MaterialComments.reset)
    dialog.addEventListener('keydown',event => {
      if (event.key === 'Escape' && wire) {
        event.preventDefault()
        wire = null
        renderWireState()
      }
    })
    $('#material-canvas').addEventListener('scroll', () => { if (dialog.open && graph()) drawWires() })
    resizeObserver?.disconnect()
    resizeObserver = new ResizeObserver(() => { if (dialog.open && graph()) drawWires() })
    resizeObserver.observe($('#material-canvas'))
    cards().addEventListener('pointerdown',beginCardMove)
    cards().addEventListener('pointermove',moveCard)
    cards().addEventListener('pointerup',endCardMove)
    cards().addEventListener('pointercancel',() => { if (gesture?.kind === 'card') { gesture = null; redrawCards() } })
    const frame = $('#material-preview-frame')
    frame.addEventListener('pointerdown',beginOrbit)
    frame.addEventListener('pointermove',orbit)
    for (const event of ['pointerup','pointercancel']) frame.addEventListener(event,() => { if (gesture?.kind === 'orbit') gesture = null })
  }

  function open() {
    if (!host.visible() || dialog.open) return
    selection = graph()?.nodes[0]?.id
    wire = pending = null
    controlPreset = ''
    shownRevision = undefined
    status('')
    dialog.showModal()
    refresh()
  }

  function refresh() {
    if (!dialog?.open || !host.visible()) return
    const current = state()
    if (shownRevision === current.revision && shownPrefix === host.prefix()) return
    shownRevision = current.revision
    shownPrefix = host.prefix()
    MaterialLayout.sync()
    MaterialDuplicate.sync()
    MaterialTransfer.sync()
    render()
    schedulePreview()
  }

  function render() {
    const material = graph()
    $('#material-empty').hidden = Boolean(material)
    $('#material-export-sbs').hidden = !material
    $('#material-body').hidden = !material
    renderReview()
    if (!material) { releasePreview(); return }
    if (!material.nodes.some(node => node.id === selection)) selection = material.nodes[0]?.id
    if (!material.nodes.some(node => node.id === wire)) wire = null
    const settings = $('#material-settings')
    settings.dataset.revision = state().revision
    settings.dataset.name = material.name
    settings.dataset.seed = material.seed
    settings.innerHTML = `
      <label>Name<input name="name" value="${html(material.name)}" required maxlength="80"></label>
      <label>Seed<input name="seed" type="number" value="${material.seed}" min="0" max="4294967295" step="1" required></label>
      <button type="submit">Save material</button>`
    const overlaps = material.nodes.some((n,i)=>material.nodes.slice(0,i).some(m=>
      Math.abs(n.at[0]-m.at[0]) < 176 && Math.abs(n.at[1]-m.at[1]) < 84))
    const arrange = dialog.querySelector('[data-material-action="arrange"]')
    arrange.disabled = material.nodes.length < 2
    dialog.querySelector('[data-material-action="layout"]').disabled = material.nodes.length < 2
    arrange.textContent = overlaps ? 'Separate overlapping nodes' : 'Arrange nodes'
    MaterialComments.sync()
    redrawCards()
    renderInspector()
    renderControls()
    renderPresets()
    renderOutputs()
    renderApply()
    renderPreviewControls()
  }

  function positionOf(node) {
    const material=graph()
    const [left,top] = [...material.nodes,...(material.comments||[])].reduce(([x,y],item) => [Math.min(x,item.at[0]),Math.min(y,item.at[1])],[0,0])
    return [node.at[0]-left+12,node.at[1]-top+12]
  }

  function redrawCards() {
    const material = graph()
    let width = 620, height = 310
    const markup = material.nodes.map(node => {
      const [x,y] = positionOf(node)
      const ports = material.ports[node.id]
      width = Math.max(width,x+220)
      height = Math.max(height,y+135+ports.inputs.length*24)
      return `<article class="material-card" data-material-card="${html(node.id)}" data-signal="${ports.output}" data-selected="${selection === node.id}" style="--x:${x}px;--y:${y}px">
        <button type="button" class="material-card-title" data-material-select="${html(node.id)}" aria-pressed="${selection === node.id}">
          <strong>${html(node.label)}</strong><small>${labelFor(node.spec.kind)}${node.bypassed?' · Bypassed':''}</small>
        </button>
        ${ports.inputs.map(({name,required,type}) => `<button type="button" class="material-in" data-material-port="${name}" data-node="${html(node.id)}" data-type="${type}" aria-label="${html(node.label)} ${name} input">
          <i></i>${html(name)}${required ? '' : ' (optional)'}</button>`).join('')}
        <button type="button" class="material-out" data-material-source="${html(node.id)}" aria-label="${html(node.label)} output">${ports.output}<i></i></button>
      </article>`
    }).join('')
    const [commentWidth,commentHeight]=MaterialComments.paint(positionOf)
    cards().style.width = Math.max(width,commentWidth)+'px'
    cards().style.height = Math.max(height,commentHeight)+'px'
    $('#material-nodes').innerHTML = markup
    renderWireState()
    drawWires()
  }

  function drawWires() {
    const canvas = $('#material-wires')
    if (!canvas) return
    // The scrollable board can span far more than the reachable wires. Paint only
    // the visible part of the canvas and project card endpoints into that view.
    const viewport = $('#material-canvas')
    const [width,height] = [viewport.clientWidth,viewport.clientHeight]
    if (!width || !height) return
    const dpr = Math.min(window.devicePixelRatio || 1,2)
    canvas.style.left = viewport.scrollLeft+'px'
    canvas.style.top = viewport.scrollTop+'px'
    canvas.style.width = width+'px'
    canvas.style.height = height+'px'
    canvas.width = Math.ceil(width*dpr)
    canvas.height = Math.ceil(height*dpr)
    const context = canvas.getContext('2d')
    context.scale(dpr,dpr)
    const origin = canvas.getBoundingClientRect()
    const input = new Map([...cards().querySelectorAll('[data-material-port]')].map(el => [el.dataset.node+':'+el.dataset.materialPort,el]))
    const output = new Map([...cards().querySelectorAll('[data-material-source]')].map(el => [el.dataset.materialSource,el]))
    for (const link of graph().links) {
      const a = output.get(link.source)?.querySelector('i')?.getBoundingClientRect()
      const b = input.get(link.node+':'+link.port)?.querySelector('i')?.getBoundingClientRect()
      if (!a || !b) continue
      const [x,y] = [a.x+a.width/2-origin.x,a.y+a.height/2-origin.y]
      const [u,v] = [b.x+b.width/2-origin.x,b.y+b.height/2-origin.y]
      const curve = Math.max(42,Math.abs(u-x)*0.45)
      const kind = graph().ports[link.source].output
      context.strokeStyle = {scalar:'#b9a16c',color:'#79ccc1',normal:'#a6aaf3'}[kind]
      context.lineWidth = 1.8
      context.beginPath()
      context.moveTo(x,y)
      context.bezierCurveTo(x+curve,y,u-curve,v,u,v)
      context.stroke()
    }
  }

  function renderWireState() {
    $('#material-wire-status').textContent = wire ? `Connect ${nodeName(wire)} to an input` : ''
    for (const output of cards().querySelectorAll('[data-material-source]')) {
      output.setAttribute('aria-pressed',String(output.dataset.materialSource === wire))
    }
    for (const input of cards().querySelectorAll('[data-material-port]')) {
      input.classList.toggle('material-wiring',Boolean(wire) && graph().ports[wire].output === input.dataset.type)
    }
  }

  const controlFor = (id, parameter) => graph()?.controls?.find(control =>
    control.bindings.some(binding => binding.node === id && binding.parameter === parameter))
  const controlKind = (type, step) => type === 'color' ? 'color' : step === 1 ? 'integer' : 'float'
  const controlEdit = (edit, revision) => commit({action:'controls',edit}, revision)

  function renderControls() {
    const controls = graph().controls ?? []
    $('#material-control-options').innerHTML = controls.length ? controls.map(control => {
      const color = control.kind === 'color'
      const limits = color ? '' : `min="${control.range[0]}" max="${control.range[1]}" step="${control.kind === 'integer' ? 1 : 'any'}"`
      const bound = control.bindings.map(binding => `${nodeName(binding.node)} · ${binding.parameter}`).join(', ')
      return `<form data-material-control="${html(control.id)}" data-revision="${state().revision}">
        <label>Name<input name="label" value="${html(control.label)}" required maxlength="80"></label>
        <label>Value<input name="value" type="${color ? 'color' : 'number'}" value="${html(control.value)}" ${limits} required></label>
        <small>${bound ? html(bound) : 'No bound parameters'}</small>
        <div class="material-tool-row">
          <button type="submit" aria-label="Save ${html(control.label)}">Save control</button>
          <button type="button" data-material-action="reset-control" data-id="${html(control.id)}" data-revision="${state().revision}">Reset</button>
          <button type="button" data-material-action="remove-control" data-id="${html(control.id)}" data-revision="${state().revision}">Remove control</button>
        </div>
      </form>`
    }).join('') : '<p>Expose a node parameter from the inspector.</p>'
  }

  function renderPresets() {
    const panel = $('#material-presets')
    const presets = Object.keys(graph().control_presets ?? {})
    if (!presets.includes(controlPreset)) controlPreset = ''
    panel.hidden = !graph().controls?.length
    panel.innerHTML = panel.hidden ? '' : `<h3>Control presets</h3>
      <form id="material-save-preset" data-revision="${state().revision}">
        <label>Preset name<input name="name" required maxlength="80"></label>
        <button type="submit">Save preset</button>
      </form>
      ${presets.length ? `<label>Preview values<select id="material-control-preset">
        ${opt('','Current values',controlPreset)}
        ${presets.map(name => opt(name,name,controlPreset)).join('')}
      </select></label>
      <div class="material-tool-row">
        <button type="button" data-material-action="apply-preset" data-revision="${state().revision}" ${controlPreset ? '' : 'disabled'}>Apply preset</button>
        <button type="button" data-material-action="remove-preset" data-revision="${state().revision}" ${controlPreset ? '' : 'disabled'}>Remove preset</button>
      </div>` : ''}`
  }

  function bindingControl(node, [key,[label,,type,min,max,step]]) {
    if (type !== 'number' && type !== 'color') return ''
    const current = controlFor(node.id,key), kind = controlKind(type,step)
    const choices = current ? [current] : (graph().controls ?? []).filter(control =>
      control.kind === kind && (kind === 'color' || control.range[0] >= min && control.range[1] <= max))
    const into = current ? `Restore authored value ${node.spec[key]}` : 'Choose a compatible control'
    return `<div class="material-binding">
      ${current ? `<small>Controlled by ${html(current.label)}. Authored value ${html(node.spec[key])}.</small>` : ''}
      ${choices.length ? `<label>${label} binding<select data-material-bind="${html(key)}" data-node="${html(node.id)}" data-revision="${state().revision}">
        ${opt('',into,current?.id || '')}
        ${choices.map(control => opt(control.id,control.label,current?.id || '')).join('')}
      </select></label>` : ''}
      ${current ? '' : `<button type="button" data-material-action="expose-control" data-node="${html(node.id)}" data-parameter="${html(key)}" data-label="${html(label)}" data-revision="${state().revision}">Expose ${label}</button>`}
    </div>`
  }

  function renderInspector() {
    const material = graph()
    const node = material.nodes.find(node => node.id === selection)
    if (!node) {
      inspect().innerHTML = '<p>Add a node to begin building the material.</p>'
      return
    }
    const [,parameters] = library[node.spec.kind]
    const ports = material.ports[node.id]
    const supportsBypass = ['levels','invert'].includes(node.spec.kind)
    const numeric = ([key,[label,,type,min,max,step]]) => {
      const control = controlFor(node.id,key)
      const value = control?.value ?? node.spec[key]
      return `<label>${label}<input name="${key}" type="${type}" value="${html(value)}"
        ${control ? 'disabled' : ''} ${type === 'number' ? `min="${min}" max="${max}" step="${step}" required` : ''}></label>`
    }
    const property = entry => {
      const [key,[label,,type,choices]] = entry
      return type === 'select' ? `<label>${label}<select name="${key}">${choices.map(value => opt(value,value,node.spec[key])).join('')}</select></label>` : numeric(entry)
    }
    inspect().innerHTML = `<h3>${html(node.label)}</h3>
      ${supportsBypass?`<div class="material-bypass">
        <button type="button" id="material-bypass" data-material-action="toggle-bypass" data-node="${html(node.id)}"
          data-revision="${state().revision}" aria-pressed="${Boolean(node.bypassed)}" ${ports.can_bypass?'':'disabled'}>Bypass processor</button>
        <p class="muted">${ports.can_bypass?'Bypass uses the source directly. Node settings stay editable.':'Connect the scalar source before bypassing.'}</p>
      </div>`:''}
      <form id="material-node-settings" data-id="${html(node.id)}" data-revision="${state().revision}">
        <label>Label<input name="label" value="${html(node.label)}" maxlength="80" required></label>
        ${Object.entries(parameters).map(entry => property(entry) + bindingControl(node,entry)).join('')}
        <div class="material-tool-row"><button type="submit">Save node</button><button type="button" data-material-action="remove-node">Remove</button></div>
      </form>
      ${material.ports[node.id].inputs.map(({name,type,required}) => {
        const connected = material.links.find(link => link.node === node.id && link.port === name)?.source ?? ''
        return `<label>${html(name)} input<select data-material-connect="${name}" data-node="${html(node.id)}" data-revision="${state().revision}">
          ${opt('',required ? 'Choose source' : 'None',connected)}
          ${material.nodes.filter(other => other.id !== node.id && material.ports[other.id].output === type)
            .map(other => opt(other.id,other.label,connected)).join('')}
        </select></label>`
      }).join('')}`
  }

  function renderOutputs() {
    const material = graph()
    $('#material-outputs').innerHTML = `<h3>Outputs</h3>${Object.entries(outputs).map(([key,[label,type]]) => {
      const source = material.outputs[key] ?? ''
      return `<label>${label}<select data-material-output="${key}" data-revision="${state().revision}">
        ${opt('','Unassigned',source)}
        ${material.nodes.filter(node => material.ports[node.id].output === type).map(node => opt(node.id,node.label,source)).join('')}
      </select></label>`
    }).join('')}`
  }

  function renderApply() {
    const sculpt = state().sculpt
    const options = sculpt?.summary.materials.flatMap((name,index) => (sculpt.material_tiles?.[index] ?? []).map(tile => [name,tile])) ?? []
    const apply = $('#material-apply-controls')
    if (!options.length) {
      apply.innerHTML = '<p>Place a UV-mapped mesh in this project.</p>'
      return
    }
    apply.innerHTML = `<form id="material-apply" data-revision="${state().revision}">
      <label>Material slot<select name="slot">${options.map(([name,tile]) => opt(JSON.stringify([name,tile]), name+' · '+tile)).join('')}</select></label>
      <label>Map size<select name="size">${[128,256,512].map(size => opt(String(size),size,'256')).join('')}</select></label>
      <label class="material-check"><input name="replace" type="checkbox">Replace all texture layers, masks and the normal map in this slot</label>
      <button type="submit" ${graph().outputs['base-color'] ? '' : 'disabled'}>Apply material</button>
      ${graph().outputs['base-color'] ? '' : '<p>Assign a base color to apply the graph.</p>'}
    </form>`
  }

  function renderPreviewControls() {
    for (const button of dialog.querySelectorAll('.material-preview-bar button')) {
      button.setAttribute('aria-pressed',String(button.dataset.materialAction === preview))
    }
    $('#material-preview-frame').dataset.preview = preview
    $('#material-preview-options').innerHTML = preview === 'surface'
      ? `<label>Shape<select id="material-view-mesh">${opt('sphere','Sphere',mesh)}${opt('plane','Plane',mesh)}</select></label>
        <label>Yaw<input id="material-yaw" type="range" min="-180" max="180" value="${yaw}"></label>
        <label>Pitch<input id="material-pitch" type="range" min="-80" max="80" value="${pitch}"></label>`
      : `${preview === 'map' ? `<label>Map<select id="material-preview-channel">${Object.entries(outputs).map(([key,[label]]) => opt(key,label,channel)).join('')}</select></label>` : ''}
        <label>Export size<select id="material-map-size">${[128,256,512,1024].map(size => opt(String(size),size,String(mapSize))).join('')}</select></label>
        <label>Export depth<select id="material-map-depth">${[8,16].map(bits => opt(String(bits),bits,String(depth))).join('')}</select></label>
        <button type="button" data-material-action="download" ${preview === 'map' && !graph().outputs[channel] || preview === 'node-map' && !selection ? 'disabled' : ''}>Download PNG</button>`
  }

  function renderReview() {
    const review = $('#material-review')
    review.hidden = !pending
    if (!pending) { review.replaceChildren(); return }
    const stale = pending.revision !== state().revision
    const attempt = pending.edit
    const description = (() => {
      if (attempt.action === 'set_graph') {
        return [
          attempt.name !== undefined && attempt.name !== graph()?.name ? `Saved name: ${graph()?.name ?? 'None'} · Attempted name: ${attempt.name}` : '',
          attempt.seed !== undefined ? `Saved seed: ${graph()?.seed ?? 'None'} · Attempted seed: ${attempt.seed}` : '',
        ].filter(Boolean).join(' · ')
      }
      if (attempt.action === 'connect') {
        const saved = graph()?.links.find(link => link.node === attempt.node && link.port === attempt.port)?.source
        return `${nodeName(attempt.node)} · ${attempt.port} input · Saved source: ${saved ? nodeName(saved) : 'None'} · Attempted source: ${attempt.source ? nodeName(attempt.source) : 'Disconnect'}`
      }
      if (attempt.action === 'assign') {
        const saved = graph()?.outputs[attempt.output]
        return `${outputs[attempt.output][0]} · Saved source: ${saved ? nodeName(saved) : 'None'} · Attempted source: ${attempt.source ? nodeName(attempt.source) : 'Clear'}`
      }
      if (attempt.action === 'set_node') {
        const saved = graph()?.nodes.find(node => node.id === attempt.id)
        const pairs = []
        if (attempt.label !== undefined) pairs.push(`Label: ${saved?.label ?? 'None'} → ${attempt.label}`)
        if (attempt.at) pairs.push(`Position: ${saved?.at.join(', ') ?? 'None'} → ${attempt.at.join(', ')}`)
        if (attempt.spec) {
          for (const [key,value] of Object.entries(attempt.spec)) {
            if (saved?.spec[key] !== value) pairs.push(`${key.replaceAll('_',' ')}: ${saved?.spec[key] ?? 'None'} → ${value}`)
          }
        }
        return `Node ${nodeName(attempt.id)} · ${pairs.join(' · ')}`
      }
      return 'Attempted ' + attempt.action.replaceAll('_',' ') + ' at revision ' + pending.revision + '.'
    })()
    review.innerHTML = `<p role="alert">${html(pending.error)}</p><p>${html(description)}</p>
      <div class="material-tool-row">${stale ? pending.reviewed === state().revision
        ? '<button type="button" data-material-action="retry">Apply to reviewed revision</button>'
        : '<button type="button" data-material-action="review">Review latest</button>' : ''}
      <button type="button" data-material-action="discard">Discard</button></div>`
  }

  function status(text) { $('#material-status').textContent = text }

  async function commit(edit,revision = state().revision) {
    if (saving) return false
    saving = true
    let error = ''
    status('Saving…')
    const saved = await host.commit(edit,revision,message => { error = message })
    saving = false
    pending = saved ? null : {edit,revision,error:error || 'The material edit was not saved.'}
    status(saved ? 'Saved' : '')
    render()
    if (saved) schedulePreview()
    return saved
  }

  function captureSpec(node,fields) {
    const [,parameters] = library[node.spec.kind]
    const spec = {kind:node.spec.kind}
    for (const [key,[, ,type]] of Object.entries(parameters)) {
      const value = fields.get(key)
      spec[key] = value === null ? node.spec[key] : type === 'number' ? Number(value) : value
    }
    return spec
  }

  function submit(event) {
    event.preventDefault()
    const form = event.target
    const fields = new FormData(form)
    const revision = Number(form.dataset.revision)
    if (form.id === 'material-settings') {
      const name = String(fields.get('name')).trim()
      const seed = Number(fields.get('seed'))
      if (!name) return status('Enter a material name.')
      const edit = {action:'set_graph'}
      if (name !== form.dataset.name) edit.name = name
      if (seed !== Number(form.dataset.seed)) edit.seed = seed
      if (edit.name === undefined && edit.seed === undefined) return status('No material settings changed.')
      return commit(edit,revision)
    }
    if (form.id === 'material-node-settings') {
      const node = graph().nodes.find(item => item.id === form.dataset.id)
      const label = String(fields.get('label')).trim()
      const spec = captureSpec(node,fields)
      const edit = {action:'set_node',id:node.id}
      if (label !== node.label) edit.label = label
      if (Object.keys(spec).some(key => spec[key] !== node.spec[key])) edit.spec = spec
      if (edit.label === undefined && edit.spec === undefined) return status('No node parameters changed.')
      return commit(edit,revision)
    }
    if (form.dataset.materialControl) {
      const id = form.dataset.materialControl
      const control = graph().controls.find(item => item.id === id)
      const value = control.kind === 'color' ? fields.get('value') : Number(fields.get('value'))
      return controlEdit({action:'set',id,value,label:String(fields.get('label')).trim()},revision)
    }
    if (form.id === 'material-save-preset') {
      const name = String(fields.get('name')).trim()
      if (!name) return status('Enter a preset name.')
      controlEdit({action:'save_preset',name},revision).then(saved => {
        if (saved) $('#material-control-preset')?.focus({preventScroll:true})
      })
      return
    }
    if (form.id === 'material-apply') return applyToMesh(fields,revision)
  }

  function change(event) {
    const control = event.target
    if (control.matches('#material-apply [name=slot]')) {
      control.form.elements.replace.checked = false
      return
    }
    if (control.id === 'material-control-preset') {
      controlPreset = control.value
      for (const button of $('#material-presets').querySelectorAll('[data-material-action]')) {
        button.disabled = !controlPreset
      }
      releasePreview()
      schedulePreview()
      return
    }
    if (control.dataset.materialBind) {
      const {materialBind:parameter,node,revision} = control.dataset
      const edit = control.value ? {action:'bind',id:control.value,node,parameter} : {action:'unbind',node,parameter}
      return controlEdit(edit,Number(revision))
    }
    if (control.dataset.materialConnect) return commit({action:'connect',node:control.dataset.node,port:control.dataset.materialConnect,source:control.value || null},Number(control.dataset.revision))
    if (control.dataset.materialOutput) return commit({action:'assign',output:control.dataset.materialOutput,source:control.value || null},Number(control.dataset.revision))
    if (control.id === 'material-preview-channel') { channel = control.value; releasePreview() }
    else if (control.id === 'material-view-mesh') mesh = control.value
    else if (control.id === 'material-map-size') { mapSize = Number(control.value); return }
    else if (control.id === 'material-map-depth') { depth = Number(control.value); return }
    else return
    renderPreviewControls()
    schedulePreview()
  }

  async function click(event) {
    const button = event.target.closest('button')
    if (!button) return
    const {materialSelect,materialSource,materialPort,materialAction,node} = button.dataset
    if (materialSelect) {
      if (gesture?.moved) return
      selection = materialSelect
      redrawCards()
      renderInspector()
      if (preview === 'node-map') schedulePreview()
    } else if (materialSource) {
      wire = wire === materialSource ? null : materialSource
      renderWireState()
    } else if (materialPort && wire) {
      if (graph().ports[wire].output !== button.dataset.type) return status('Choose an input with the same signal type.')
      const source = wire
      wire = null
      await commit({action:'connect',node,port:materialPort,source})
    } else if (materialAction === 'close') dialog.close()
    else if (['create-slate','create-sbs','create-empty'].includes(materialAction)) {
      const preset = materialAction.slice(7)
      const name = {slate:'Weathered slate',sbs:'Mineral glaze',empty:'Untitled material'}[preset]
      await commit({action:'new',preset,name,seed:0})
    } else if (materialAction === 'layout') {
      MaterialLayout.open(selection)
    } else if (materialAction === 'duplicate') {
      MaterialDuplicate.open(selection)
    } else if (materialAction === 'transfer') {
      MaterialTransfer.open(selection)
    } else if (materialAction === 'arrange') {
      if (await commit({action:'arrange'})) {
        $('#material-canvas').scrollTo(0,0)
        status('Arranged nodes from sources to outputs.')
      }
    } else if (materialAction === 'add-node') {
      const kind = $('#material-kind').value
      const [name,parameters] = library[kind]
      const existing = graph()
      let id = kind, number = 2
      while (existing.nodes.some(node => node.id === id)) id = kind+'-'+number++
      const spec = {kind,...Object.fromEntries(Object.entries(parameters).map(([key,[,value]]) => [key,value]))}
      if (await commit({action:'add_node',id,label:name,spec})) {
        selection = id
        redrawCards()
        renderInspector()
        cards().querySelector(`[data-material-card="${CSS.escape(id)}"]`).scrollIntoView({block:'nearest',inline:'nearest'})
        if (preview === 'node-map') schedulePreview()
      }
    } else if (materialAction === 'expose-control') {
      const {parameter,label,revision} = button.dataset
      const base = (node+'-'+parameter).slice(0,42)
      const existing = graph().controls ?? []
      let id = base, number = 2
      while (existing.some(control => control.id === id)) id = base+'-'+number++
      if (await controlEdit({action:'expose',id,node,parameter,label},Number(revision))) {
        $('#material-controls').open = true
        $(`#material-control-options [data-material-control="${CSS.escape(id)}"] input[name="value"]`)?.focus({preventScroll:true})
      }
    } else if (materialAction === 'reset-control' || materialAction === 'remove-control') {
      const {id,revision} = button.dataset
      await controlEdit({action:materialAction === 'reset-control' ? 'reset' : 'remove',id},Number(revision))
    } else if (materialAction === 'apply-preset' || materialAction === 'remove-preset') {
      const action = materialAction === 'apply-preset' ? 'apply_preset' : 'remove_preset'
      if (!controlPreset) return
      if (await controlEdit({action,name:controlPreset},Number(button.dataset.revision))) {
        controlPreset = ''
        renderPresets()
        const next = $('#material-control-preset') ?? $('#material-save-preset input')
        next?.focus({preventScroll:true})
        releasePreview()
        schedulePreview()
      }
    } else if (materialAction === 'toggle-bypass') {
      const saved = graph().nodes.find(item=>item.id===node)
      const form = $('#material-node-settings')
      if (!saved || !form || form.dataset.id!==node) return
      const fields = new FormData(form)
      const spec = captureSpec(saved,fields)
      if (!form.checkValidity() || fields.get('label')!==saved.label ||
          Object.keys(spec).some(key=>spec[key]!==saved.spec[key])) {
        return status('Save the node settings before changing bypass.')
      }
      await commit({action:'set_node_bypass',id:node,bypassed:!saved.bypassed},Number(button.dataset.revision))
      $('#material-bypass')?.focus({preventScroll:true})
    } else if (materialAction === 'remove-node') {
      if (selection) await commit({action:'remove_node',id:selection})
    } else if (materialAction === 'undo' || materialAction === 'redo') {
      await host.history(materialAction,state().revision)
      pending = null
      render()
      schedulePreview()
    } else if (materialAction === 'review' && pending) {
      await host.reload()
      pending.reviewed = state().revision
      renderReview()
    } else if (materialAction === 'retry' && pending?.reviewed === state().revision) {
      await commit(pending.edit,pending.reviewed)
    } else if (materialAction === 'discard') {
      pending = null
      renderReview()
    } else if (['surface','map','node-map'].includes(materialAction)) {
      preview = materialAction
      releasePreview()
      renderPreviewControls()
      schedulePreview()
    } else if (materialAction === 'download') downloadMap()
  }

  function endpoint(revision,size,bits) {
    const parameters = new URLSearchParams({revision})
    if (controlPreset) parameters.set('control_preset',controlPreset)
    if (preview === 'surface') {
      for (const [key,value] of Object.entries({width:512,height:448,size:256, yaw,pitch,mesh})) parameters.set(key,value)
      return '/material-preview.png?' + parameters
    }
    if (preview === 'map' && !graph().outputs[channel]) return null
    if (preview === 'node-map' && !selection) return null
    parameters.set(preview === 'map' ? 'channel' : 'node',preview === 'map' ? channel : selection)
    parameters.set('width',size)
    parameters.set('height',size)
    parameters.set('depth',bits)
    return '/material-map.png?' + parameters
  }

  function releasePreview() {
    clearTimeout(previewTimer)
    request?.abort()
    request = null
    if (imageUrl) URL.revokeObjectURL(imageUrl)
    imageUrl = null
    if ($('#material-image')) {
      $('#material-image').hidden = true
      $('#material-image').removeAttribute('src')
    }
  }

  function schedulePreview() {
    clearTimeout(previewTimer)
    if (dialog.open && graph()) previewTimer = setTimeout(loadPreview,100)
  }

  async function loadPreview(retries = 2) {
    if (!dialog.open || !graph()) return
    const revision = state().revision
    request?.abort()
    if (paintedRevision !== revision || paintedPreview !== preview) releasePreview()
    const target = $('#material-preview-status')
    const path = endpoint(revision,256,8)
    if (!path || (preview === 'surface' && !Object.keys(graph().outputs).length)) {
      target.textContent = preview === 'node-map' ? 'Select a node to inspect its map.' : 'Assign an output to preview the material.'
      return
    }
    target.textContent = imageUrl ? '' : 'Rendering…'
    const controller = new AbortController()
    request = controller
    try {
      const result = await fetch(host.prefix()+path,{signal:controller.signal})
      if (result.status === 503 && retries > 0 && !controller.signal.aborted && revision === state().revision) {
        previewTimer = setTimeout(() => loadPreview(retries - 1),350)
        return
      }
      if (!result.ok) throw Error((await result.json()).error)
      const bytes = await result.blob()
      if (controller.signal.aborted || revision !== state().revision || !dialog.open) return
      if (imageUrl) URL.revokeObjectURL(imageUrl)
      imageUrl = URL.createObjectURL(bytes)
      paintedRevision = revision
      paintedPreview = preview
      const image = $('#material-image')
      image.src = imageUrl
      image.alt = preview === 'surface' ? 'Material preview on a ' + mesh : '2D preview of ' + (preview === 'map' ? outputs[channel][0] : nodeName(selection))
      image.hidden = false
      target.textContent = ''
    } catch (error) {
      if (!controller.signal.aborted) target.textContent = error.message
    }
  }

  async function downloadMap() {
    if (downloadBusy || preview === 'surface') return
    const revision = state().revision
    const path = endpoint(revision,mapSize,depth)
    if (!path) return
    const label = preview === 'map' ? channel : selection
    downloadBusy = true
    try {
      status('Baking PNG…')
      const response = await fetch(host.prefix()+path)
      if (!response.ok) throw Error((await response.json()).error)
      const blob = await response.blob()
      if (!await host.isCurrent(revision)) return
      host.download(blob,`material-${label}.png`)
      status('PNG downloaded.')
    } catch(error) { status(error.message) }
    finally { downloadBusy = false }
  }

  async function applyToMesh(fields,revision) {
    if (saving) return
    saving = true
    const [material,tile] = JSON.parse(fields.get('slot'))
    const options = {material,tile,size:Number(fields.get('size')),replace:fields.has('replace')}
    try {
      status('Baking material for the mesh…')
      const result = await fetch(host.prefix()+'/apply-material',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({revision,options})})
      if (!result.ok) throw Error((await result.json()).error)
      await host.reload()
      status('Material applied to the mesh.')
    } catch(error) { status(error.message) }
    finally { saving = false }
  }

  function beginCardMove(event) {
    const title = event.target.closest('.material-card-title')
    if (!title || event.button !== 0) return
    const id = title.dataset.materialSelect
    const node = graph().nodes.find(item => item.id === id)
    gesture = {kind:'card',id,anchor:node.at,start:[event.clientX,event.clientY],revision:state().revision, moved:false, pointer:event.pointerId}
  }

  function moveCard(event) {
    if (gesture?.kind !== 'card' || gesture.pointer !== event.pointerId) return
    const [dx,dy] = [event.clientX-gesture.start[0],event.clientY-gesture.start[1]]
    if (!gesture.moved && Math.hypot(dx,dy) < 6) return
    if (!gesture.moved) cards().setPointerCapture(event.pointerId)
    gesture.moved = true
    gesture.next = gesture.anchor.map((value,index) => Math.round(Math.max(-4096,Math.min(4096,value + [dx,dy][index]))))
    const card = cards().querySelector(`[data-material-card="${CSS.escape(gesture.id)}"]`)
    card.style.transform = `translate(${dx}px,${dy}px)`
    drawWires()
  }

  function endCardMove(event) {
    if (gesture?.kind !== 'card' || gesture.pointer !== event.pointerId) return
    const move = gesture
    gesture = null
    if (move.moved) commit({action:'set_node',id:move.id,at:move.next},move.revision)
  }

  function beginOrbit(event) {
    if (preview !== 'surface' || event.button !== 0 || !event.target.matches('img')) return
    gesture = {kind:'orbit',start:[event.clientX,event.clientY],camera:[yaw,pitch],pointer:event.pointerId}
    event.currentTarget.setPointerCapture(event.pointerId)
  }

  function orbit(event) {
    if (gesture?.kind !== 'orbit' || gesture.pointer !== event.pointerId) return
    yaw = ((gesture.camera[0]+(event.clientX-gesture.start[0])*0.65+540)%360)-180
    pitch = Math.max(-80,Math.min(80,gesture.camera[1]-(event.clientY-gesture.start[1])*0.55))
    $('#material-yaw').value = yaw
    $('#material-pitch').value = pitch
    schedulePreview()
  }

  return {markup,mount,refresh}
})()
