/* global $, apply, doc, sculptDraft */
const SculptSceneStudio = (() => {
  const get = id => $('#sculpt-scene-' + id)
  const identity = () => [[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0]]
  const dimensions = {
    box: ['width', 'height', 'depth'],
    sphere: ['diameter'],
    cylinder: ['diameter', 'height'],
    plane: ['width', 'depth'],
  }
  const title = value => value[0].toUpperCase() + value.slice(1)
  const coordinates = name => `<div class="sculpt-scene-coordinates">${['x', 'y', 'z'].map(axis =>
    `<label>${axis.toUpperCase()} <input aria-label="${name} ${axis.toUpperCase()}" name="${axis}" type="number" step="any" value="0" required></label>`).join('')}</div>`
  let revision, planRevision, running = false
  let plan = []

  function markup() {
    return `<section id="sculpt-scene-dialog" class="sculpt-camera-panel" popover role="dialog" aria-labelledby="sculpt-scene-title">
      <header class="sculpt-scene-heading"><h2 id="sculpt-scene-title">Sculpt scene</h2>
      <button type="button" popovertarget="sculpt-scene-dialog" popovertargetaction="hide">Close</button></header>
      <form id="sculpt-scene-object">
        <label>Active object<select name="object"></select></label>
        <label>Name<input name="label" maxlength="128" required></label>
        <label>Collection<input name="collection" maxlength="128"></label>
        <label>Parent<select name="parent"></select></label>
        <label class="sculpt-scene-check"><input name="keep_world" type="checkbox" checked> Keep world transform when reparenting</label>
        <fieldset><legend>Local position (m)</legend>${coordinates('Local position')}</fieldset>
        <output id="sculpt-scene-world"></output>
        <div class="sculpt-camera-actions">
          <button type="submit">Save object</button>
          <button type="button" id="sculpt-scene-duplicate">Duplicate object</button>
          <button type="button" id="sculpt-scene-remove">Remove object</button>
        </div>
      </form>
      <form id="sculpt-scene-primitive">
        <h3>Add primitive</h3>
        <label>Shape<select name="kind">${Object.keys(dimensions).map(kind => `<option value="${kind}">${title(kind)}</option>`).join('')}</select></label>
        <label>Object name<input name="label" maxlength="128" placeholder="Optional"></label>
        <label>Dimensions unit<select name="unit">
          <option value="m">Meters</option><option value="cm">Centimeters</option>
          <option value="mm">Millimeters</option><option value="in">Inches</option><option value="ft">Feet</option>
        </select></label>
        <div class="sculpt-scene-coordinates">
          ${['width', 'height', 'depth', 'diameter'].map(name => `<label>${title(name)}
            <input name="${name}" type="number" step="any" value="1" required></label>`).join('')}
        </div>
        <fieldset><legend>Position (m)</legend>${coordinates('Primitive position')}</fieldset>
        <div class="sculpt-camera-actions"><button type="submit">Queue primitive</button></div>
      </form>
      <ol id="sculpt-scene-queue" aria-label="Queued primitives" hidden></ol>
      <div class="sculpt-camera-actions">
        <button type="button" id="sculpt-scene-apply" disabled>Apply primitives</button>
        <button type="button" id="sculpt-scene-clear" hidden>Clear queue</button>
      </div>
      <p id="sculpt-scene-status" role="status"></p>
    </section>`
  }

  function scene() {
    if (doc.sculpt_scene) return doc.sculpt_scene
    if (!doc.sculpt) return {active: null, objects: []}
    return {active: 'object', objects: [{
      id: 'object', name: 'Mesh', parent: null, collection: null,
      local: identity(), world: identity(), ...doc.sculpt.summary,
    }]}
  }

  function notice(message = '') {
    get('status').textContent = message
  }

  function syncControls() {
    const current = scene()
    const object = current.objects.find(object => object.id === current.active)
    const form = get('object')
    form.hidden = !object
    if (object) {
      const {elements: fields} = form
      fields.object.replaceChildren(...current.objects.map(o => new Option(o.name, o.id)))
      fields.object.value = object.id
      fields.label.value = object.name
      fields.collection.value = object.collection || ''
      fields.parent.replaceChildren(new Option('No parent', ''), ...current.objects.filter(o => o.id !== object.id)
        .map(o => new Option(o.name, o.id)))
      fields.parent.value = object.parent || ''
      fields.keep_world.checked = true
      for (const [index, axis] of ['x', 'y', 'z'].entries()) fields[axis].value = object.local[index][3]
      const position = object.world.map(row => Number(row[3].toPrecision(6))).join(', ')
      get('world').textContent = `World position ${position} m · ${object.vertices} vertices · ${object.triangles} triangles`
    }
  }

  function syncPlan() {
    const queue = get('queue')
    queue.replaceChildren(...plan.map(operation => {
      const item = document.createElement('li')
      item.textContent = operation.name
      return item
    }))
    queue.hidden = get('clear').hidden = !plan.length
    get('apply').disabled = !plan.length || running || planRevision !== doc.revision
    if (plan.length && planRevision !== doc.revision && !running) notice('The project changed. Clear the queue and review the latest scene before creating objects.')
  }

  function sync() {
    if (revision !== doc.revision) {
      revision = doc.revision
      syncControls()
    }
    syncPlan()
  }

  async function commit(operations, base, useQueue = false) {
    if (running) return
    if (sculptDraft) { notice('Apply or discard the mesh transform before editing the scene.'); return }
    running = true
    notice()
    syncPlan()
    try {
      if (await apply([{op: 'sculpt_scene', edit: {operations}}], base, notice)) {
        if (useQueue) plan = []
        notice(useQueue ? 'Primitives added.' : 'Scene saved.')
      }
    } finally {
      running = false
      syncControls()
      syncPlan()
    }
  }

  function translation(fields, local = identity()) {
    return local.map((row, index) => [...row.slice(0, 3), fields[['x', 'y', 'z'][index]].valueAsNumber])
  }

  function freshId() {
    return 'object-' + crypto.randomUUID()
  }

  function setup() {
    const form = get('object')
    const active = () => scene().objects.find(object => object.id === scene().active)
    form.elements.object.addEventListener('change', event => commit(
      [{action: 'select', id: event.target.value}], doc.revision))
    form.addEventListener('submit', event => {
      event.preventDefault()
      event.stopPropagation()
      const object = active()
      if (!object) return
      const id = object.id
      const fields = form.elements
      const local = translation(fields, object.local)
      const parent = fields.parent.value || null
      const collection = fields.collection.value.trim() || null
      const name = fields.label.value.trim()
      const operations = []
      if (object.name !== name) operations.push({action: 'rename', id, name})
      if (object.collection !== collection) operations.push({action: 'collect', id, collection})
      if (local.some((row, index) => row[3] !== object.local[index][3])) operations.push({action: 'transform', id, local})
      if (object.parent !== parent) operations.push({action: 'reparent', id, parent, keep_world: fields.keep_world.checked})
      if (operations.length) commit(operations, doc.revision)
    })
    get('duplicate').addEventListener('click', () => {
      const object = active()
      if (!object) return
      const id = freshId()
      commit([{action:'duplicate', source:object.id, id, name:`${object.name} copy`}, {action:'select', id}], doc.revision)
    })
    get('remove').addEventListener('click', () => {
      const object = active()
      if (object) commit([{action:'remove', id:object.id}], doc.revision)
    })
    const add = get('primitive'), {elements: fields} = add
    const syncDimensions = () => {
      const shown = dimensions[fields.kind.value]
      for (const name of ['width', 'height', 'depth', 'diameter']) {
        fields[name].disabled = !shown.includes(name)
        fields[name].closest('label').hidden = fields[name].disabled
      }
    }
    fields.kind.addEventListener('change', syncDimensions)
    syncDimensions()
    add.addEventListener('submit', event => {
      event.preventDefault()
      event.stopPropagation()
      if (plan.length && planRevision !== doc.revision) return
      if (plan.length === 127) { notice('Apply this batch before queuing more primitives.'); return }
      const kind = fields.kind.value
      const sizes = dimensions[kind].map(name => [name, fields[name].valueAsNumber])
      if (sizes.some(([, value]) => !Number.isFinite(value) || value <= 0)) {
        notice('Enter a positive number for each dimension.')
        return
      }
      const id = freshId()
      planRevision = doc.revision
      plan.push({action:'create_primitive', id, name:fields.label.value.trim() || title(kind),
        unit:fields.unit.value, primitive:{kind, ...Object.fromEntries(sizes)}, local:translation(fields)})
      fields.label.value = ''
      notice()
      syncPlan()
    })
    get('apply').addEventListener('click', () => {
      if (!plan.length) return
      commit([...plan, {action:'select', id:plan.at(-1).id}], planRevision, true)
    })
    get('clear').addEventListener('click', () => {
      plan = []
      notice()
      syncPlan()
    })
    get('dialog').addEventListener('toggle', event => {
      if (event.newState === 'open') {
        sync()
        syncControls()
      }
    })
  }
  return {markup, setup, sync}
})()
