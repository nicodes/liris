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
        <label class="draw-scene-stretch-option"><input name="scaleKeys" type="checkbox"> Stretch local keys and visibility cuts</label>
        <div class="symbol-actions">
          <button id="draw-scenes-stretch" type="button" hidden>Preview stretch</button>
          <button type="submit">Save scene</button>
        </div>
      </form>
      <section id="draw-scenes-stretch-review" aria-labelledby="draw-scenes-stretch-heading" hidden>
        <h3 id="draw-scenes-stretch-heading" tabindex="-1">Stretch preview</h3>
        <p id="draw-scenes-stretch-summary"></p>
        <ul id="draw-scenes-stretch-moves"></ul>
        <label>Proposed local frame<input id="draw-scenes-stretch-frame" type="number" min="0" max="0" step="1"></label>
        <img id="draw-scenes-stretch-image" alt="Proposed scene at the selected local frame">
      </section>
      <details id="draw-scenes-time-tools">
        <summary>Insert or remove frames</summary>
        <div class="symbol-fields">
          <label>Time edit<select id="draw-scenes-time-operation">
            <option value="insert">Insert after local frame</option>
            <option value="remove">Remove from local frame</option>
          </select></label>
          <label>Time edit local frame<input id="draw-scenes-time-frame" type="number" min="0" max="0" step="1" value="0" required></label>
          <label>Frame count<input id="draw-scenes-time-count" type="number" min="1" max="10000" step="1" value="1" required></label>
        </div>
        <p>Inserting extends a hold or slows a tween crossing the edit. Removing a saved key or an entire visibility span needs a separate edit.</p>
        <div class="symbol-actions">
          <button id="draw-scenes-time-preview" type="button">Preview frame time</button>
          <button id="draw-scenes-time-apply" type="button" class="cta" disabled>Apply frame time</button>
        </div>
        <section id="draw-scenes-time-review" hidden aria-labelledby="draw-scenes-time-heading">
          <h3 id="draw-scenes-time-heading" tabindex="-1">Frame time review</h3>
          <p id="draw-scenes-time-summary"></p>
          <ul id="draw-scenes-time-moves"></ul>
          <img id="draw-scenes-time-image" alt="Scene after the proposed frame time edit">
        </section>
      </details>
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
  const proposedFrame=node('stretch-frame'), proposedImage=node('stretch-image')
  const timeOperation=node('time-operation'), timeFrame=node('time-frame'), timeCount=node('time-count')
  let id='', revision, boundProject, pending=false, reviewed, timeReview, timeEpoch=0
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

  function clearStretch() {
    reviewed=null
    node('stretch-review').hidden=true
    proposedImage.removeAttribute('src')
    node('stretch-moves').replaceChildren()
  }

  function stretchReady() {
    return reviewed && reviewed.id===id && reviewed.revision===revision
      && reviewed.frames===edit.elements.frames.valueAsNumber && edit.elements.scaleKeys.checked
  }

  function showProposedFrame() {
    if (!stretchReady() || !proposedFrame.validity.valid || !Number.isInteger(proposedFrame.valueAsNumber)) return
    proposedImage.src=hooks.stretchedFrame(id,reviewed.frames,revision,proposedFrame.valueAsNumber)
  }

  function clearFrameTime() {
    timeEpoch++
    timeReview=null
    node('time-review').hidden=true
    node('time-image').removeAttribute('src')
    node('time-moves').replaceChildren()
  }

  function timeFields() {
    return {id,operation:timeOperation.value,frame:timeFrame.valueAsNumber,count:timeCount.valueAsNumber}
  }

  function timeReady() {
    const draft=timeFields()
    const frames=current()?.frames||0
    return timeFrame.validity.valid && timeCount.validity.valid && Number.isInteger(draft.frame)
      && Number.isInteger(draft.count) && (draft.operation==='insert'
        ? frames+draft.count<=10000
        : draft.count<frames && draft.frame+draft.count<=frames)
  }

  function choose(next, resetFrame=true) {
    clearFrameTime()
    clearStretch()
    edit.elements.scaleKeys.checked=false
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
      timeFrame.max=scene.frames-1
      timeFrame.value=resetFrame ? 0 : Math.min(timeFrame.valueAsNumber||0,scene.frames-1)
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
    const requested=edit.elements.scaleKeys.checked && edit.elements.frames.valueAsNumber!==current()?.frames
    if (stale && reviewed) clearStretch()
    if (stale && timeReview) clearFrameTime()
    for (const field of [timeOperation,timeFrame,timeCount]) field.disabled=blocked||index<0
    node('time-preview').disabled=blocked||index<0||!timeReady()
    node('time-apply').disabled=blocked||!timeReview
    node('stretch').hidden=!edit.elements.scaleKeys.checked
    node('stretch').disabled=blocked||index<0||!requested||!edit.elements.frames.validity.valid
    proposedFrame.disabled=blocked
    add.querySelector('button[type=submit]').disabled=blocked||count>=32
    edit.querySelector('button[type=submit]').disabled=blocked||index<0||requested&&!stretchReady()
    picker.disabled=blocked
    frame.disabled=blocked
    for (const field of [add.elements.name,add.elements.frames,edit.elements.name,edit.elements.frames,edit.elements.scaleKeys]) field.disabled=blocked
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
  dialog.addEventListener('close',clearFrameTime)
  node('reload').addEventListener('click',()=>{
    const draft=timeFields()
    report('')
    reload()
    if (id===draft.id && Number.isFinite(draft.frame) && Number.isFinite(draft.count)) {
      timeOperation.value=draft.operation
      timeFrame.value=draft.frame
      timeCount.value=draft.count
      sync()
    }
  })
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
  for (const control of [edit.elements.scaleKeys,edit.elements.frames]) {
    control.addEventListener('input',()=>{clearStretch();report('');sync()})
  }
  proposedFrame.addEventListener('change',showProposedFrame)
  node('stretch').addEventListener('click',async()=>{
    const scene=current(), frames=edit.elements.frames.valueAsNumber
    if(!scene||pending||!edit.elements.frames.validity.valid||revision!==hooks.state().revision) return
    const expected=revision, project=boundProject, selected=id
    pending=true
    clearStretch()
    report('Reviewing scene stretch…')
    sync()
    try {
      const result=await hooks.stretch(selected,frames,expected)
      if (!dialog.open || project!==hooks.project() || id!==selected || expected!==hooks.state().revision) return
      reviewed={id:selected,frames,revision:result.revision,plan:result.plan}
      const before=result.before.scenes.find(row=>row.id===selected)
      const after=result.after.scenes.find(row=>row.id===selected)
      node('stretch-summary').textContent=`Local frames ${before.frames} to ${after.frames}. Cut at timeline frame ${before.end} → ${after.end}. ${result.moved_key_frame_count} key frames and ${result.retimed_visibility_count} visibility spans move.`
      const changes=[
        ...result.samples.keys.map(move=>`${move.layer} · frame ${move.from} → ${move.to}`),
        ...result.samples.visibility_spans.map(move=>`${move.layer} · span ${move.from.start}–${move.from.end} → ${move.to.start}–${move.to.end}`),
      ]
      node('stretch-moves').replaceChildren(...changes.slice(0,8).map(text=>{
        const item=document.createElement('li')
        item.textContent=text
        return item
      }))
      const omitted=result.moved_key_frame_count+result.retimed_visibility_count-8
      if (omitted>0) {
        const item=document.createElement('li')
        item.textContent=`${omitted} more changes`
        node('stretch-moves').append(item)
      }
      proposedFrame.max=frames-1
      proposedFrame.value=Math.round((frame.valueAsNumber||0)*(frames-1)/Math.max(1,before.frames-1))
      node('stretch-review').hidden=false
      showProposedFrame()
      report('Stretch preview ready.')
      node('stretch-heading').focus()
    } catch(error) {
      if(dialog.open && project===hooks.project()) report(error.message)
    } finally {pending=false;sync()}
  })
  for (const field of [timeOperation,timeFrame,timeCount]) {
    field.addEventListener('input',()=>{clearFrameTime();report('');sync()})
  }
  node('time-preview').addEventListener('click',async()=>{
    if (node('time-preview').disabled) return
    const request=timeFields(), expected=revision, project=boundProject
    const old=current().frames
    const length=request.operation==='insert'?old+request.count:old-request.count
    const sample=Math.min(request.operation==='insert'?request.frame+1:request.frame,length-1)
    clearFrameTime()
    const epoch=timeEpoch
    pending=true
    report('Reviewing frame time…')
    sync()
    try {
      const result=await hooks.frameTime({...request,revision:expected,sample})
      if (!dialog.open || project!==hooks.project() || expected!==hooks.state().revision || epoch!==timeEpoch) return
      if (result.revision!==expected || !result.plan) throw Error('Studio returned a different time edit.')
      const before=result.before.scenes.find(row=>row.id===id), after=result.after.scenes.find(row=>row.id===id)
      const last=result.after.timeline_frames
      node('time-summary').textContent=`Scene length ${before.frames} → ${after.frames} frames. Cut ${before.end} → ${after.end}. ${result.moved_key_frame_count} keys move; ${result.retimed_visibility_count} spans change. Timeline ${result.before.timeline_frames} → ${last} frames. No keys are removed. Preview shows local frame ${sample}.`
      const changes=[
        ...result.samples.keys.map(move=>`${move.layer} · frame ${move.from} → ${move.to}`),
        ...result.samples.visibility_spans.map(move=>`${move.layer} · span [${move.from.start}, ${move.from.end}) → [${move.to.start}, ${move.to.end})`),
      ].slice(0,8)
      const omitted=result.moved_key_frame_count+result.retimed_visibility_count-changes.length
      if (omitted) changes.push(`${omitted} more changes`)
      node('time-moves').replaceChildren(...changes.map(text=>{
        const item=document.createElement('li')
        item.textContent=text
        return item
      }))
      node('time-image').src='data:image/svg+xml;charset=utf-8,'+encodeURIComponent(result.svg)
      node('time-review').hidden=false
      timeReview={...request,plan:result.plan}
      report('Frame time preview ready.')
      node('time-heading').focus()
    } catch(error) {
      if (dialog.open && project===hooks.project() && epoch===timeEpoch) report(error.message)
    } finally {pending=false;sync()}
  })
  node('time-apply').addEventListener('click',()=>{
    if (!node('time-apply').disabled) commit([{action:'frame_time',...timeReview}])
  })
  edit.addEventListener('submit',event=>{
    event.preventDefault()
    const scene=current()
    if (!scene) return
    const name=edit.elements.name.value.trim(), frames=edit.elements.frames.valueAsNumber
    if (!name) {report('Enter a scene name.');return}
    const edits=[]
    if (frames!==scene.frames && edit.elements.scaleKeys.checked) {
      if (!stretchReady()) {report('Preview this stretch before saving.');return}
      edits.push({action:'resize',id,frames,scale_keys:true,plan:reviewed.plan})
    }
    if (name!==scene.name) edits.push({action:'rename',id,name})
    if (frames!==scene.frames && !edit.elements.scaleKeys.checked) edits.push({action:'resize',id,frames})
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
