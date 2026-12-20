function drawShiftKeysMarkup() {
  return `<dialog id="draw-shift-keys" aria-labelledby="draw-shift-heading">
    <h2 id="draw-shift-heading">Shift Draw keys</h2>
    <p id="draw-shift-scope"></p>
    <form id="draw-shift-form">
      <label>Layer<select id="draw-shift-layer"></select></label>
      <fieldset id="draw-shift-selection"><legend>Keys to move</legend><div id="draw-shift-options"></div></fieldset>
      <label>Shift (frames)<input id="draw-shift-by" type="number" min="-2147483648" max="2147483647" step="1" value="1" required></label>
      <div class="symbol-actions">
        <button id="draw-shift-preview" type="submit">Preview shift</button>
        <button id="draw-shift-apply" type="button">Apply shift</button>
      </div>
    </form>
    <p id="draw-shift-result" role="status"></p>
    <ol id="draw-shift-moves" aria-label="Previewed key moves" hidden></ol>
    <div class="symbol-actions">
      <button id="draw-shift-reload" type="button" hidden>Load latest keys</button>
      <button id="draw-shift-close" type="button">Close key shift</button>
    </div>
  </dialog>`
}

function createDrawShiftKeysEditor(hooks) {
  const node=id=>document.getElementById('draw-shift-'+id)
  const dialog=document.getElementById('draw-shift-keys')
  const properties={x:'X',y:'Y',opacity:'Opacity',rotation:'Rotation',scale_x:'Scale X',scale_y:'Scale Y',
    anchor_x:'Anchor X',anchor_y:'Anchor Y',shape:'Shape'}
  let session
  function status(text) { node('result').textContent=text }
  function current(entry) {
    return dialog.open && session===entry && hooks.active() && hooks.project()===entry.project
  }
  function stale(entry) { return entry.revision!==hooks.state().revision }
  function selected() {
    return [...node('options').querySelectorAll('input:checked')].map(input=>({
      frame:Number(input.dataset.frame),property:input.value,
    }))
  }
  function sync() {
    node('open').hidden=!hooks.active() || !hooks.state()?.timeline
    if (!session || !dialog.open) return
    if (!current(session)) { dialog.close(); return }
    const blocked=session.pending || stale(session)
    node('layer').disabled=blocked || !session.layers?.length
    node('selection').disabled=blocked
    node('by').disabled=blocked
    node('preview').disabled=blocked || !selected().length || !node('by').checkValidity()
    node('apply').disabled=blocked || !session.plan?.applied
    node('reload').hidden=!stale(session) || session.pending
    if (stale(session) && !session.pending) status('The project changed. Load the latest keys before applying a shift.')
  }
  function clearPlan() {
    session.plan=null
    node('moves').replaceChildren()
    node('moves').hidden=true
    status('')
  }
  function showKeys(selection=[]) {
    clearPlan()
    const layer=session.layers.find(item=>item.id===node('layer').value)
    const checked=new Set(selection.map(key=>`${key.frame}:${key.property}`))
    const choices=[]
    for (const key of layer?.keyframes || []) {
      for (const [property,label] of Object.entries(properties)) {
        if (key[property]===undefined) continue
        const row=document.createElement('label'), input=document.createElement('input')
        input.type='checkbox'
        input.value=property
        input.dataset.frame=key.frame
        input.checked=checked.has(`${key.frame}:${property}`)
        row.append(input,`Frame ${key.frame} · ${label}`)
        choices.push(row)
      }
    }
    node('options').replaceChildren(...choices)
    if (!choices.length) status('This timeline has no editable keys to shift.')
    sync()
  }
  async function load(layerId, selection) {
    const entry=session
    entry.pending=true
    entry.revision=hooks.state().revision
    sync()
    try {
      const scope=entry.scene ? await hooks.read(entry.scene,entry.revision) : hooks.state()
      if (!current(entry) || stale(entry)) return
      entry.layers=(scope.layers || []).filter(layer=>layer.keyframes?.length && !layer.locked)
      node('scope').textContent=entry.scene ? `Scene: ${scope.name || entry.scene} · Local frames` : 'Project timeline'
      node('layer').replaceChildren(...entry.layers.map(layer=>new Option(layer.name||layer.id,layer.id)))
      if (entry.layers.some(layer=>layer.id===layerId)) node('layer').value=layerId
      showKeys(selection)
    } catch(error) {
      if (current(entry)) status(error.message)
    } finally {
      if (current(entry)) {entry.pending=false;sync()}
    }
  }
  function open(scene,layer) {
    if (!hooks.active() || dialog.open) return
    session={scene,project:hooks.project(),revision:hooks.state().revision,layers:[],plan:null,pending:false}
    node('by').value=1
    node('options').replaceChildren()
    clearPlan()
    dialog.showModal()
    load(layer)
  }
  node('open').addEventListener('click',()=>open(null,hooks.state().selection))
  node('close').addEventListener('click',()=>dialog.close())
  node('reload').addEventListener('click',()=>load(node('layer').value))
  dialog.addEventListener('close',()=>{session=null})
  node('layer').addEventListener('change',()=>showKeys())
  for (const id of ['selection','by']) node(id).addEventListener('input',()=>{
    clearPlan()
    sync()
  })
  node('form').addEventListener('submit',async event=>{
    event.preventDefault()
    const entry=session
    if (!entry || entry.pending || stale(entry)) return
    const edit={id:node('layer').value,by:node('by').valueAsNumber,keys:selected()}
    if (!edit.keys.length || !Number.isInteger(edit.by) || !node('by').checkValidity()) return
    clearPlan()
    entry.pending=true
    sync()
    try {
      const response=await fetch(`${entry.project}/preview-shift-keys`,{
        method:'POST',headers:{'Content-Type':'application/json'},
        body:JSON.stringify({revision:entry.revision,scene:entry.scene,edit}),
      })
      const result=await response.json()
      if (!current(entry) || stale(entry)) return
      if (response.status===409) await hooks.refresh()
      if (!response.ok) throw Error(result.error || 'Could not preview the key shift.')
      entry.plan=result.plan
      entry.edit=edit
      const {requested,applied,minimum,maximum,moves}=result.plan
      const limit=requested>maximum ? result.plan.maximum_limit : requested<minimum ? result.plan.minimum_limit : null
      const stop=limit?.type==='key' ? ` · Stops at ${properties[limit.property]} key on frame ${limit.frame}`
        : limit ? ` · Stops at frame ${limit.frame} boundary` : ''
      status(`Requested ${requested} · Available ${minimum} to ${maximum} · Accepted ${applied} frames${stop}`)
      node('moves').replaceChildren(...moves.map(move=>{
        const item=document.createElement('li')
        item.textContent=`${properties[move.property]}: ${move.frame} → ${move.to}`
        return item
      }))
      node('moves').hidden=!moves.length
    } catch(error) {
      if (current(entry)) status(error.message)
    } finally {
      if (current(entry)) {entry.pending=false;sync()}
    }
  })
  node('apply').addEventListener('click',async()=>{
    const entry=session
    if (!entry?.plan?.applied || entry.pending || stale(entry)) return
    const change={op:'shift_draw_keys',...entry.edit}
    const batch=entry.scene ? [{op:'edit_draw_scene',edit:{action:'edit',id:entry.scene,changes:[change]}}] : [change]
    const moved=entry.plan.moves.map(move=>({frame:move.to,property:move.property}))
    entry.pending=true
    sync()
    try {
      if (await hooks.apply(batch,entry.revision,status) && current(entry)) {
        await load(change.id,moved)
        if (current(entry) && !stale(entry)) status('Key shift saved.')
      }
    } finally {
      if (current(entry)) {entry.pending=false;sync()}
    }
  })
  return {open,sync}
}
