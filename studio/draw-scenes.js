function drawScenesMarkup() {
  return `<dialog id="draw-scenes" aria-labelledby="draw-scenes-title">
    <h2 id="draw-scenes-title">Draw scenes</h2>
    <p id="draw-scenes-duration"></p>
    <p id="draw-scenes-status" role="status"></p>
    <form id="draw-scenes-new">
      <div class="symbol-fields">
        <label>New scene name<input name="name" required maxlength="80"></label>
        <label>New scene frames<input name="frames" type="number" min="1" max="10000" step="1" value="12" required></label>
      </div>
      <button type="submit" class="cta">Add scene</button>
    </form>
    <section id="draw-scenes-selected" aria-label="Selected scene" hidden>
      <label>Scene<select id="draw-scenes-picker"></select></label>
      <div class="symbol-actions">
        <button id="draw-scenes-previous" type="button">Previous scene</button>
        <button id="draw-scenes-next" type="button">Next scene</button>
      </div>
      <img id="draw-scenes-preview" alt="Sequence at the selected frame">
      <div class="symbol-fields">
        <label>Local frame<input id="draw-scenes-frame" type="number" min="0" max="0" step="1" value="0"></label>
        <output id="draw-scenes-frame-label" aria-live="polite"></output>
      </div>
      <div class="symbol-actions">
        <button id="draw-scenes-stage" type="button">Show on stage</button>
        <button id="draw-scenes-artwork" type="button">Edit scene artwork</button>
      </div>
      <form id="draw-scenes-edit">
        <div class="symbol-fields">
          <label>Scene name<input name="name" required maxlength="80"></label>
          <label>Scene frames<input name="frames" type="number" min="1" max="10000" step="1" required></label>
        </div>
        <button type="submit">Save scene</button>
      </form>
      <div class="symbol-actions">
        <button id="draw-scenes-earlier" type="button">Move earlier</button>
        <button id="draw-scenes-later" type="button">Move later</button>
        <button id="draw-scenes-duplicate" type="button">Duplicate scene</button>
        <button id="draw-scenes-delete" type="button">Delete scene…</button>
      </div>
      <div class="symbol-actions" id="draw-scenes-delete-review" hidden>
        <button id="draw-scenes-confirm" type="button">Confirm scene deletion</button>
        <button id="draw-scenes-keep" type="button">Keep scene</button>
      </div>
    </section>
    <div class="symbol-actions">
      <button id="draw-scenes-reload" type="button" hidden>Load latest scenes</button>
      <button id="draw-scenes-close" type="button">Close scenes</button>
    </div>
  </dialog>`
}

function createDrawScenesEditor(hooks) {
  const node=key=>document.getElementById('draw-scenes-'+key)
  const dialog=document.getElementById('draw-scenes')
  const add=node('new'), edit=node('edit'), picker=node('picker'), frame=node('frame'), image=node('preview')
  let id='', revision, boundProject, pending=false
  const rows=()=>hooks.state().scene_sequence?.scenes||[]
  const current=()=>rows().find(row=>row.id===id)
  const report=text=>{node('status').textContent=text}
  const nextId=()=>{
    const definitions=hooks.state().symbols?.definitions||{}
    const layers=[...(hooks.state().layers||[]),...(hooks.state().groups||[])]
    let suffix=1
    while(Object.hasOwn(definitions,'scene-'+suffix) || layers.some(item=>item.id==='draw-scene-scene-'+suffix)) suffix++
    return 'scene-'+suffix
  }

  function preview() {
    const scene=current()
    if (!scene || !frame.validity.valid || !Number.isInteger(frame.valueAsNumber)) return
    const absolute=scene.start+frame.valueAsNumber
    node('frame-label').value=`Timeline frame ${absolute} · ${scene.start}–${scene.end-1}`
    image.src=hooks.preview(revision,absolute)
  }

  function choose(next, resetFrame=true) {
    id=next
    const scenes=rows()
    if (!current()) id=scenes[0]?.id||''
    const scene=current()
    picker.replaceChildren(...scenes.map(row=>new Option(`${row.name} (${row.frames} frames)`,row.id)))
    picker.value=id
    node('selected').hidden=!scene
    node('delete-review').hidden=true
    if (scene) {
      edit.elements.name.value=scene.name
      edit.elements.frames.value=scene.frames
      frame.max=scene.frames-1
      if (resetFrame) frame.value=0
      else if (frame.valueAsNumber>=scene.frames) frame.value=scene.frames-1
      preview()
    } else image.removeAttribute('src')
    sync()
  }

  function sync() {
    node('open').hidden=!hooks.active()
    if (!dialog.open) return
    if (!hooks.active() || boundProject!==hooks.project()) {dialog.close();return}
    const state=hooks.state(), sequence=state.scene_sequence
    const frames=sequence?.scene_frames||0, total=state.timeline?.frames||0
    node('duration').textContent=frames===total ? `${frames} scene frames`
      : `${frames} scene frames · ${total} timeline frames (${total-frames} retained after scenes)`
    const stale=revision!==state.revision
    const index=rows().findIndex(row=>row.id===id), count=rows().length
    const blocked=pending||stale
    add.querySelector('button[type=submit]').disabled=blocked||count>=32
    edit.querySelector('button[type=submit]').disabled=blocked||index<0
    picker.disabled=blocked
    frame.disabled=blocked
    for (const field of [add.elements.name,add.elements.frames,edit.elements.name,edit.elements.frames]) field.disabled=blocked
    for (const key of ['stage','artwork','duplicate','delete','confirm']) node(key).disabled=blocked||index<0
    node('duplicate').disabled ||= count>=32
    for (const key of ['previous','earlier']) node(key).disabled=blocked||index<=0
    for (const key of ['next','later']) node(key).disabled=blocked||index<0||index>=count-1
    node('reload').hidden=!stale||pending
    if (stale&&!pending) report('The project changed. Load the latest scenes before editing.')
  }

  function reload(next=id) {
    revision=hooks.state().revision
    choose(next)
  }

  async function commit(edits, next=id) {
    if (!dialog.open || pending || boundProject!==hooks.project() || revision!==hooks.state().revision || !edits.length) return
    pending=true
    let problem
    sync()
    try {
      const previous=hooks.state().timeline?.frames||0
      const saved=await hooks.apply(edits.map(edit=>({op:'edit_draw_scene',edit})),revision,error=>{problem=error})
      if (!dialog.open || boundProject!==hooks.project()) return
      if (saved) {
        reload(next)
        const resulting=hooks.state().timeline?.frames||0
        report(previous===resulting?'Scene sequence saved.':`Scene sequence saved. Timeline ${previous} → ${resulting} frames.`)
      } else report(problem||'Scene edit could not be saved.')
    } finally {pending=false;sync()}
  }

  node('open').addEventListener('click',()=>{
    boundProject=hooks.project()
    add.reset()
    revision=hooks.state().revision
    dialog.showModal()
    report('')
    choose(hooks.initialScene()||id)
  })
  node('close').addEventListener('click',()=>dialog.close())
  node('reload').addEventListener('click',()=>{report('');reload()})
  picker.addEventListener('change',()=>choose(picker.value))
  frame.addEventListener('change',preview)
  image.addEventListener('error',()=>{if (dialog.open && !pending) report('Preview unavailable. Load the latest scenes and try again.')})
  add.addEventListener('submit',async event=>{
    event.preventDefault()
    const into=nextId(), name=add.elements.name.value.trim(), frames=add.elements.frames.valueAsNumber
    if (!name) {report('Enter a scene name.');return}
    await commit([{action:'create',id:into,name,frames}],into)
    if (id===into) add.elements.name.value=''
  })
  edit.addEventListener('submit',event=>{
    event.preventDefault()
    const scene=current()
    if (!scene) return
    const name=edit.elements.name.value.trim(), frames=edit.elements.frames.valueAsNumber
    if (!name) {report('Enter a scene name.');return}
    const edits=[]
    if (name!==scene.name) edits.push({action:'rename',id,name})
    if (frames!==scene.frames) edits.push({action:'resize',id,frames})
    commit(edits)
  })
  const move=(delta,reorder)=>{
    const index=rows().findIndex(row=>row.id===id)+delta
    if (rows()[index]) {
      if (reorder) commit([{action:'reorder',id,index}])
      else choose(rows()[index].id)
    }
  }
  node('earlier').addEventListener('click',()=>move(-1,true))
  node('later').addEventListener('click',()=>move(1,true))
  node('previous').addEventListener('click',()=>move(-1,false))
  node('next').addEventListener('click',()=>move(1,false))
  node('duplicate').addEventListener('click',()=>{
    const scene=current(), into=nextId()
    if (scene) commit([{action:'duplicate',id,into,name:[...scene.name].slice(0,74).join('')+' copy'}],into)
  })
  node('delete').addEventListener('click',()=>{node('delete-review').hidden=false;node('confirm').focus()})
  node('keep').addEventListener('click',()=>{node('delete-review').hidden=true;node('delete').focus()})
  node('confirm').addEventListener('click',()=>commit([{action:'delete',id}]))
  node('stage').addEventListener('click',()=>{
    const scene=current()
    if (!scene || !Number.isInteger(frame.valueAsNumber) || !frame.validity.valid) return
    dialog.close()
    hooks.seek(scene.start+frame.valueAsNumber)
  })
  node('artwork').addEventListener('click',()=>{
    if (!current()) return
    dialog.close()
    hooks.artwork(id)
  })
  return {sync}
}
