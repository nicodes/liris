function gradientPresetsMarkup() {
  return `<dialog id="gradient-presets-dialog" aria-labelledby="gradient-presets-heading">
    <form>
      <h2 id="gradient-presets-heading">Gradient presets</h2>
      <label>Project presets <select id="gradient-presets-list"></select></label>
      <p id="gradient-presets-target" hidden></p>
      <div class="gradient-presets-actions">
        <button type="button" id="gradient-presets-new">New preset</button>
        <button type="button" id="gradient-presets-apply">Apply to selected shape</button>
        <button type="button" id="gradient-presets-delete">Delete preset</button>
      </div>
      <fieldset id="gradient-presets-edit">
        <legend>Preset</legend>
        <div class="gradient-presets-grid">
          <label>ID <input id="gradient-presets-id" maxlength="64" required></label>
          <label>Name <input id="gradient-presets-name" maxlength="80" required></label>
          <label>Type <select id="gradient-presets-kind"><option value="linear">Linear</option><option value="radial">Radial</option></select></label>
          <label>Spread <select id="gradient-presets-spread"><option value="pad">Pad</option><option value="repeat">Repeat</option><option value="reflect">Reflect</option></select></label>
          <label>Repeats <input id="gradient-presets-repeats" type="number" min="1" max="100" step="1" required></label>
        </div>
        <div id="gradient-presets-stops" aria-label="Gradient stops"></div>
        <div class="gradient-presets-actions">
          <button type="button" id="gradient-presets-add">Add stop</button>
          <button type="button" id="gradient-presets-sample">Use selected fill</button>
          <button type="button" id="gradient-presets-save" class="cta">Save preset</button>
        </div>
      </fieldset>
      <details id="gradient-presets-transfer">
        <summary>Transfer between projects</summary>
        <label>Preset JSON <input type="file" id="gradient-presets-file" accept=".json,application/json"></label>
        <label><input type="checkbox" id="gradient-presets-replace"> Replace matching preset IDs</label>
        <div class="gradient-presets-actions">
          <button type="button" id="gradient-presets-import">Import</button>
          <button type="button" id="gradient-presets-export">Download presets</button>
        </div>
      </details>
      <p id="gradient-presets-status" role="status"></p><p id="gradient-presets-error" role="alert" hidden></p>
      <div class="gradient-presets-actions">
        <button type="button" id="gradient-presets-refresh" hidden>Load latest revision</button>
        <button type="button" id="gradient-presets-close">Close</button>
      </div>
    </form>
  </dialog>`
}

function setupGradientPresets(context) {
  const get = key => document.querySelector('#gradient-presets-' + key)
  const dialog = get('dialog')
  let revision, presets = [], editing = null, working = false, stale = false, dirty = false
  const blank = () => ({kind:'linear',spread:'pad',repeats:1,stops:[{offset:0,color:'#292d4f'},{offset:1,color:'#f2a365'}]})

  function sync() {
    const blocked = working || stale
    const selected = context.selected()
    const vector = selected && selected.kind !== 'raster'
    get('target').hidden = !vector
    if (vector) get('target').textContent = 'Selected shape · ' + (selected.name || selected.id)
    get('edit').disabled = blocked
    for (const key of ['list','new','export','file','replace']) get(key).disabled = blocked
    get('apply').disabled = blocked || dirty || !editing || !vector || selected.locked
    get('delete').disabled = blocked || !editing
    get('sample').disabled = blocked || !selected?.gradient
    get('add').disabled = blocked || get('stops').children.length >= 64
    get('import').disabled = blocked || !get('file').files.length
    get('refresh').hidden = !stale
    get('close').disabled = working
  }

  function row(stop, index) {
    const item = document.createElement('fieldset')
    item.className = 'gradient-presets-stop'
    item.innerHTML = `<legend>Stop ${index + 1}</legend>
      <label>Color <input data-stop="color" type="color"></label>
      <label>Position <input data-stop="offset" type="number" min="0" max="1" step="any" required></label>
      <label>Opacity <input data-stop="opacity" type="number" min="0" max="1" step="any" required></label>
      <label>Midpoint <input data-stop="midpoint" type="number" min=".13" max=".87" step="any"></label>
      <button type="button" data-remove-stop>Remove stop</button>`
    const hex = stop.color.length === 4 ? '#' + [...stop.color.slice(1)].map(c => c+c).join('') : stop.color
    for (const [key,value] of Object.entries({color:hex,offset:stop.offset,opacity:stop.opacity??1,midpoint:stop.midpoint??''})) {
      item.querySelector(`[data-stop="${key}"]`).value = value
    }
    return item
  }

  function showPaint(paint) {
    get('kind').value = paint.kind
    get('spread').value = paint.spread ?? 'pad'
    get('repeats').value = paint.repeats ?? 1
    get('stops').replaceChildren(...paint.stops.map(row))
  }

  function readPaint() {
    const stops = [...get('stops').children].map(item => {
      const input = key => item.querySelector(`[data-stop="${key}"]`)
      const stop = {color:input('color').value,offset:input('offset').valueAsNumber,opacity:input('opacity').valueAsNumber}
      if (input('midpoint').value) stop.midpoint = input('midpoint').valueAsNumber
      return stop
    })
    return {kind:get('kind').value,spread:get('spread').value,repeats:get('repeats').valueAsNumber,stops}
  }

  function showPreset(id) {
    const preset = presets.find(item => item.id === id)
    editing = preset?.id ?? null
    get('list').value = editing ?? ''
    get('id').value = editing ?? ''
    get('id').readOnly = Boolean(editing)
    get('name').value = preset?.name ?? ''
    showPaint(preset?.paint ?? blank())
    dirty = false
    sync()
  }

  function updateList(report, id) {
    revision = report.revision
    presets = report.presets
    get('list').replaceChildren(new Option('New preset',''),...presets.map(preset=>new Option(preset.name,preset.id)))
    showPreset(id)
  }

  async function send(path, edit) {
    const response = await fetch(context.prefix + '/' + path + (edit ? '' : '?revision=' + revision),edit ? {
      method:'POST', headers:{'Content-Type':'application/json'}, body:JSON.stringify({revision,edit}),
    } : undefined)
    if (response.status === 409) stale = true
    if (!response.ok) await context.reply(response)
    return response
  }

  async function perform(action) {
    if (working) return
    working = true
    get('error').hidden = true
    get('status').textContent = ''
    sync()
    try { await action() }
    catch (failure) {
      get('error').textContent = failure.message
      get('error').hidden = false
    } finally { working = false; sync() }
  }

  async function read(id) {
    revision = context.revision()
    const report = await context.reply(await send('gradient-presets'))
    stale = false
    updateList(report,id ?? report.presets[0]?.id)
  }

  async function commit(edit, message, id) {
    const report = await context.reply(await send('gradient-presets', edit))
    await context.reload()
    updateList(report,id)
    get('status').textContent = message
  }

  get('list').addEventListener('change',()=>showPreset(get('list').value))
  get('new').addEventListener('click',()=>showPreset(''))
  get('edit').addEventListener('input',()=>{dirty = true;sync()})
  get('stops').addEventListener('click',event=>{
    if (!event.target.matches('[data-remove-stop]') || get('stops').children.length <= 2) return
    const paint=readPaint()
    paint.stops.splice([...get('stops').children].indexOf(event.target.closest('fieldset')),1)
    showPaint(paint)
    dirty = true
    sync()
  })
  get('add').addEventListener('click',()=>{
    const paint = readPaint()
    const prior = paint.stops.at(-2), last = paint.stops.at(-1)
    paint.stops.splice(-1,0,{color:prior.color,offset:(prior.offset+last.offset)/2,opacity:prior.opacity})
    showPaint(paint)
    get('stops').children[paint.stops.length-2].querySelector('input').focus()
    dirty = true
    sync()
  })
  get('sample').addEventListener('click',()=>{
    const gradient = context.selected()?.gradient
    if (gradient) {
      showPaint(gradient)
      dirty = true
      sync()
    }
  })
  get('save').addEventListener('click',()=>{
    if (![...get('edit').querySelectorAll('input')].every(input=>input.reportValidity())) return
    const id = get('id').value.trim(), name = get('name').value.trim()
    perform(()=>commit({action:'save',id,name,paint:readPaint(),replace:Boolean(editing)},'Preset saved.',id))
  })
  get('apply').addEventListener('click',()=>{
    const target = context.selected()?.id
    if (target) perform(()=>commit({action:'apply',id:editing,targets:[target]}, 'Gradient applied to the selected shape.',editing))
  })
  get('delete').addEventListener('click',()=>perform(()=>commit({action:'remove',id:editing},'Preset deleted. Applied fills remain editable.','')))
  get('file').addEventListener('change',sync)
  get('import').addEventListener('click',()=>perform(async()=>{
    const file = get('file').files[0]
    if (!file || file.size>512*1024) throw Error('Choose a preset JSON file of at most 512 KiB.')
    const bundle = JSON.parse(await file.text())
    await commit({action:'import',bundle,replace:get('replace').checked},'Presets imported.',bundle.presets?.[0]?.id)
    get('file').value = ''
  }))
  get('export').addEventListener('click',()=>perform(async()=>{
    const response = await send('gradient-presets.json')
    context.download(await response.blob(),'gradient-presets.json')
  }))
  get('refresh').addEventListener('click',()=>perform(async()=>{await context.reload();await read(editing)}))
  get('close').addEventListener('click',()=>dialog.close())
  dialog.querySelector('form').addEventListener('submit',event=>event.preventDefault())
  dialog.addEventListener('cancel',event=>{if(working)event.preventDefault()})
  dialog.addEventListener('close',context.focus)
  return ()=>{
    if(dialog.open)return
    stale=false
    dialog.showModal()
    perform(()=>read())
  }
}
