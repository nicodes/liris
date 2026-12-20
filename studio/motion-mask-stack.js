/* global $, doc, mode, projectPrefix, busy, apply, jsonReply, reloadState, focusControl, itemLocked */
const MotionMaskStack = (() => {
  const field = name => $('#mask-stack-'+name)
  let session

  function validSession() {
    return session && mode === 'video' && session.prefix === projectPrefix &&
      doc.layers.some(layer=>layer.id===session.layer)
  }

  function clearPreview() {
    session?.request?.abort()
    if (session) {
      session.request = null
      session.reviewed = null
      if (session.url) URL.revokeObjectURL(session.url)
      session.url = null
    }
    field('image').removeAttribute('src')
    field('image').hidden = true
  }

  function update() {
    if (!session) return
    if (!validSession()) {
      field('dialog').close()
      return
    }
    const stale = session.revision !== doc.revision
    if (stale && !session.saving) {
      clearPreview()
      field('status').textContent = 'The project changed. Close and reopen the stack to review the saved masks.'
    }
    const locked = itemLocked(doc.layers.find(layer=>layer.id===session.layer))
    field('preview').disabled = stale || locked || busy || Boolean(session.request || session.saving)
    field('save').disabled = field('preview').disabled || !session.reviewed
    field('close').disabled = Boolean(session.saving)
    field('add').disabled = Boolean(session.saving) || field('rows').children.length >= 8
    for (const control of field('form').querySelectorAll('input,select,[data-stack-action]')) {
      control.disabled = Boolean(session.saving) || control.dataset.edge === 'true'
    }
  }

  function readRows() {
    return Array.from(field('rows').children,row=>{
      const read = name => row.querySelector('[data-field="'+name+'"]')
      const dimensions = Object.fromEntries(['x','y','width','height'].map(name=>[name,
        read(name).value === '' ? null : read(name).valueAsNumber]))
      return {id:row.dataset.id,shape:read('shape').value,mode:read('mode').value,...dimensions}
    })
  }

  function paintRows(items) {
    field('rows').replaceChildren()
    for (const [index,item] of items.entries()) {
      const row = document.createElement('fieldset')
      row.dataset.id = item.id
      row.innerHTML = `<legend>Shape ${index+1}</legend>
        <div class="mask-stack-fields">
          <label>Shape type<select data-field="shape"><option value="rectangle">Rectangle</option><option value="ellipse">Ellipse</option></select></label>
          <label>Operation<select data-field="mode"><option value="add">Add</option><option value="subtract">Subtract</option></select></label>
          ${[['x','Left'],['y','Top'],['width','Width'],['height','Height']].map(([key,label])=>
            `<label>${label} (px)<input required type="number" data-field="${key}" step="any" min="${key==='x'||key==='y'?-16384:0.000001}" max="16384"></label>`).join('')}
        </div>
        <div class="mask-stack-actions">
          <button type="button" data-stack-action="up" data-edge="${index===0}" aria-label="Move shape ${index+1} up">Move up</button>
          <button type="button" data-stack-action="down" data-edge="${index===items.length-1}" aria-label="Move shape ${index+1} down">Move down</button>
          <button type="button" data-stack-action="remove" aria-label="Remove shape ${index+1}">Remove</button>
        </div>`
      for (const input of row.querySelectorAll('[data-field]')) input.value = item[input.dataset.field] ?? ''
      field('rows').append(row)
    }
    field('empty').hidden = items.length > 0
    update()
  }

  function invalidate() {
    clearPreview()
    if (session.revision===doc.revision) field('status').textContent = ''
    update()
  }

  function ensureDialog() {
    if (field('dialog')) return
    document.body.insertAdjacentHTML('beforeend',`<dialog id="mask-stack-dialog" aria-labelledby="mask-stack-title">
      <header><h2 id="mask-stack-title">Layer mask stack</h2><button type="button" id="mask-stack-close">Close</button></header>
      <form id="mask-stack-form">
        <p id="mask-stack-layer"></p>
        <p>Shapes use pixels from the layer’s top left. Apply them from top to bottom. Add first starts transparent. Subtract first starts with the whole picture.</p>
        <label>Preview frame<input id="mask-stack-frame" type="number" min="0" step="1" required></label>
        <p id="mask-stack-empty">An empty stack leaves the layer’s other masks in place.</p>
        <div id="mask-stack-rows"></div>
        <button type="button" id="mask-stack-add">Add mask shape</button>
        <p id="mask-stack-status" role="status"></p>
        <img id="mask-stack-image" alt="Draft layer mask preview" hidden>
        <div class="mask-stack-actions">
          <button type="submit" id="mask-stack-preview">Preview stack</button>
          <button type="button" class="cta" id="mask-stack-save" disabled>Apply stack</button>
        </div>
      </form>
    </dialog>`)
    field('close').addEventListener('click',()=>field('dialog').close())
    field('dialog').addEventListener('cancel',event=>{if(session?.saving) event.preventDefault()})
    field('dialog').addEventListener('close',()=>{
      const opener = session?.opener
      clearPreview()
      session = null
      focusControl(opener)
    })
    field('form').addEventListener('input',()=>{if(session)invalidate()})
    field('add').addEventListener('click',()=>{
      if (!validSession()) return
      const items=readRows(), layer=doc.layers.find(layer=>layer.id===session.layer)
      const reserved=new Set(items.map(item=>item.id))
      let next=1
      while(reserved.has('mask-'+next)) next++
      items.push({id:'mask-'+next,shape:'rectangle',mode:'add',x:0,y:0,
        width:Math.min(16384,layer.width),height:Math.min(16384,layer.height)})
      invalidate()
      paintRows(items)
      focusControl(field('rows').lastElementChild.querySelector('select'))
    })
    field('rows').addEventListener('click',event=>{
      const button=event.target.closest('[data-stack-action]')
      if (!button || !validSession()) return
      const items=readRows(), index=items.findIndex(item=>item.id===button.closest('fieldset').dataset.id)
      const action=button.dataset.stackAction
      let next=index
      if (action==='remove') items.splice(index,1)
      else {
        next=index+(action==='up'?-1:1)
        if (next<0 || next>=items.length) return
        ;[items[index],items[next]]=[items[next],items[index]]
      }
      invalidate()
      paintRows(items)
      const item=field('rows').children[Math.min(next,items.length-1)]
      const target=item?.querySelector('[data-stack-action="'+action+'"]:not(:disabled)')
      focusControl(target || item?.querySelector('select') || field('add'))
    })
    field('form').addEventListener('submit',preview)
    field('save').addEventListener('click',save)
  }

  async function preview(event) {
    event.preventDefault()
    if (!validSession() || field('preview').disabled) return
    const current=session
    clearPreview()
    const shapes=readRows(), frame=field('frame').valueAsNumber
    const query=new URLSearchParams({revision:current.revision,frame,mask_draft:JSON.stringify({layer:current.layer,shapes})})
    const request=new AbortController()
    current.request=request
    update()
    field('status').textContent='Rendering mask preview…'
    let url
    try {
      const response=await fetch(current.prefix+'/motion.png?'+query,{signal:request.signal,cache:'no-store'})
      if (response.status===409) await reloadState()
      if (!response.ok) await jsonReply(response)
      url=URL.createObjectURL(await response.blob())
      const image=new Image()
      image.src=url
      await image.decode()
      if (session!==current || request.signal.aborted || current.revision!==doc.revision) return
      current.url=url
      url=null
      current.reviewed=shapes
      field('image').src=current.url
      field('image').hidden=false
      field('status').textContent=`Reviewed frame ${frame}.`
    } catch(error) {
      if (session===current && !request.signal.aborted) field('status').textContent=error.message
    } finally {
      if (url) URL.revokeObjectURL(url)
      if (current.request===request) current.request=null
      if (session===current) update()
    }
  }

  async function save() {
    if (!validSession() || field('save').disabled) return
    const current=session, shapes=current.reviewed
    current.saving=true
    field('status').textContent='Saving mask stack…'
    update()
    try {
      const error=message=>field('status').textContent=message
      if (await apply([{op:'edit_motion',edit:{kind:'set_mask_stack',layer:current.layer,shapes}}],current.revision,error)
          && session===current) field('dialog').close()
    } finally {
      current.saving=false
      if (session===current) update()
    }
  }

  function open(layer,frame,opener) {
    const picture=doc.layers.find(candidate=>candidate.id===layer)
    if (!picture || itemLocked(picture) || busy) return
    ensureDialog()
    session={layer,revision:doc.revision,prefix:projectPrefix,opener}
    field('layer').textContent=picture.name || layer
    field('frame').max=doc.timeline.frames-1
    field('frame').value=frame
    field('status').textContent=''
    paintRows(doc.motion_scene?.layers?.[layer]?.shape_masks ?? [])
    field('dialog').showModal()
  }

  return {open,sync:update}
})()
