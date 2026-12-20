/* global $, doc, layers, lockedNodes, mode, projectPrefix, jsonReply, reloadState */
const PhotoActionsStudio = (() => {
  const el=name=>$('#photo-action-'+name)
  const kinds={
    exposure:['Exposure','stops',-20,20,'any',0.5],
    posterize:['Posterize','levels',2,255,1,8],
    threshold:['Threshold','level',1,255,1,128],
    desaturate:['Desaturate'],invert:['Invert'],
  }
  let session, pending, preview

  function markup(){
    return `<dialog id="photo-action-dialog" aria-labelledby="photo-action-title">
      <header><h2 id="photo-action-title">Photo actions</h2><button id="photo-action-close" type="button">Close</button></header>
      <div class="photo-action-body">
        <div class="photo-action-controls">
          <label>Saved action<select id="photo-action-select"></select></label>
          <button type="button" id="photo-action-new">New action</button>
          <button type="button" id="photo-action-latest" hidden>Load latest</button>
        </div>
        <form id="photo-action-form">
          <div class="photo-action-fields">
            <label>Action ID<input id="photo-action-id" maxlength="48" required></label>
            <label>Name<input id="photo-action-name" maxlength="96" required></label>
          </div>
          <ol id="photo-action-steps" aria-label="Ordered steps"></ol>
          <div class="photo-action-controls">
            <button id="photo-action-add" type="button">Add step</button>
            <button type="submit" id="photo-action-save">Save action</button>
            <button id="photo-action-remove" type="button">Remove saved action</button>
          </div>
        </form>
        <details>
          <summary>Transfer action JSON</summary>
          <label>Portable definition<textarea id="photo-action-transfer" rows="5" spellcheck="false"></textarea></label>
          <div class="photo-action-controls">
            <button type="button" id="photo-action-export">Show definition JSON</button>
            <button type="button" id="photo-action-import">Use JSON as new draft</button>
          </div>
        </details>
        <div class="photo-action-controls">
          <label>Target raster layer<select id="photo-action-target"></select></label>
          <button type="button" id="photo-action-preview">Preview action</button>
          <button type="button" id="photo-action-replay">Apply reviewed action</button>
        </div>
        <section id="photo-action-compare" aria-label="Action preview" hidden>
          <figure><img id="photo-action-before" alt="Saved target raster"><figcaption>Before</figcaption></figure>
          <figure><img id="photo-action-after" alt="Proposed target raster"><figcaption>After</figcaption></figure>
        </section>
      </div>
      <p id="photo-action-status" role="status"></p>
      <p id="photo-action-error" role="alert" hidden></p>
    </dialog>`
  }

  function status(text='',error=''){
    el('status').textContent=text
    el('error').textContent=error
    el('error').hidden=!error
  }

  function discardPreview(){
    if(preview) for(const src of [preview.before,preview.after]) URL.revokeObjectURL(src)
    preview=null
    el('compare').hidden=true
    el('before').removeAttribute('src')
    el('after').removeAttribute('src')
    el('replay').disabled=true
  }

  function synced(){
    return session && session.revision===doc?.revision && !session.conflict
  }

  function state(){
    const ok=synced(), source=session?.selected
    const clean=ok && source && !session.dirty && el('target').value
    const rows=el('steps').children
    el('add').disabled=Boolean(pending)||rows.length>=12
    el('save').disabled=!ok||Boolean(pending)
    el('remove').disabled=!ok||!source||Boolean(pending)
    el('preview').disabled=!clean||Boolean(pending)
    el('replay').disabled=!clean||Boolean(pending)||!preview
    el('latest').hidden=ok||!session
    el('latest').disabled=Boolean(pending)
    el('select').disabled=Boolean(pending)
    el('new').disabled=Boolean(pending)
    el('target').disabled=Boolean(pending)
    el('id').disabled=el('name').disabled=Boolean(pending)
    el('import').disabled=Boolean(pending)
    el('export').disabled=Boolean(pending)
    el('dialog').setAttribute('aria-busy',String(Boolean(pending)))
    for(const [index,row] of Array.from(rows).entries()){
      for(const field of row.querySelectorAll('select,input'))field.disabled=Boolean(pending)
      row.querySelector('[data-direction="-1"]').disabled=Boolean(pending)||index===0
      row.querySelector('[data-direction="1"]').disabled=Boolean(pending)||index===rows.length-1
      row.querySelector('[data-remove]').disabled=Boolean(pending)||rows.length<=1
    }
  }

  function markDirty(){
    if(!session)return
    session.dirty=true
    discardPreview()
    state()
  }

  function row(step){
    const li=document.createElement('li')
    li.className='photo-action-step'
    const selector=document.createElement('select')
    selector.setAttribute('aria-label','Adjustment')
    selector.replaceChildren(...Object.entries(kinds).map(([value,[label]])=>new Option(label,value)))
    selector.value=step.kind
    const field=document.createElement('label')
    const buttons=document.createElement('div')
    buttons.className='photo-action-step-buttons'
    function parameter(value){
      const [,key,min,max,increment,fallback]=kinds[selector.value]
      field.replaceChildren()
      field.hidden=!key
      if(!key)return
      field.append(key==='stops'?'Stops':key==='levels'?'Levels':'Level')
      const control=document.createElement('input')
      control.type='number'
      control.required=true
      control.min=min
      control.max=max
      control.step=increment
      control.value=value??fallback
      field.append(control)
    }
    parameter(step[kinds[step.kind][1]])
    selector.addEventListener('change',()=>parameter())
    for(const [offset,label] of [[-1,'Move step up'],[1,'Move step down']]){
      const button=document.createElement('button')
      button.type='button'
      button.dataset.direction=offset
      button.textContent=offset<0?'↑':'↓'
      button.setAttribute('aria-label',label)
      button.onclick=()=>{
        const other=offset<0?li.previousElementSibling:li.nextElementSibling
        if(!other)return
        if(offset<0)other.before(li)
        else other.after(li)
        markDirty()
        selector.focus()
      }
      buttons.append(button)
    }
    const remove=document.createElement('button')
    remove.type='button'
    remove.dataset.remove=''
    remove.textContent='Remove'
    remove.setAttribute('aria-label','Remove step')
    remove.onclick=()=>{
      const next=li.nextElementSibling||li.previousElementSibling
      li.remove()
      markDirty()
      next?.querySelector('select').focus()
    }
    buttons.append(remove)
    li.append(selector,field,buttons)
    return li
  }

  function definition(){
    if(!el('form').reportValidity())return null
    return {version:1,id:el('id').value,name:el('name').value,
      steps:Array.from(el('steps').children,li=>{
        const kind=li.querySelector('select').value, key=kinds[kind][1]
        return key?{kind,[key]:li.querySelector('input').valueAsNumber}:{kind}
      })}
  }

  function fill(definition,selected){
    session.selected=selected
    session.original=selected?JSON.stringify(definition):null
    session.conflict=false
    session.dirty=!selected
    el('select').value=selected||''
    el('id').readOnly=Boolean(selected)
    el('id').value=definition.id
    el('name').value=definition.name
    el('steps').replaceChildren(...definition.steps.map(row))
    discardPreview()
    state()
  }

  function freshDraft(){
    fill({id:'',name:'',steps:[{kind:'exposure',stops:0.5}]},null)
    el('id').focus()
  }

  function listTargets(){
    const target=el('target'), existing=target.value
    const eligible=Array.from(layers.values()).filter(layer=>layer.kind==='raster' && !layer.locked &&
      !layer.track_locked && !layer.raster?.sequence && !layer.raster?.smart)
    const choices=eligible.map(layer=>new Option(layer.name||layer.id,layer.id))
    target.replaceChildren(...choices)
    if(existing && eligible.some(layer=>layer.id===existing))target.value=existing
    else if(doc.selection && eligible.some(layer=>layer.id===doc.selection))target.value=doc.selection
    if(!choices.length)target.replaceChildren(new Option('No editable raster',''))
  }

  async function request(origin,revision,operation){
    const response=await fetch(origin.prefix+'/photo-actions',{
      method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({revision,operation}),
    })
    if(response.status===409)await reloadState()
    if(!response.ok)return jsonReply(response)
    return operation.action==='preview'?response.blob():jsonReply(response)
  }

  async function readList(origin,preferred,preserve=false){
    const revision=doc.revision
    const data=await request(origin,revision,{action:'list'})
    if(session!==origin || revChanged(revision,data))return
    origin.revision=revision
    origin.actions=data.actions
    const found=data.actions.find(item=>item.id===preferred)
    el('select').replaceChildren(new Option('Choose saved action',''),...data.actions.map(item=>new Option(item.name,item.id)))
    listTargets()
    if(preserve && origin.dirty){
      origin.conflict=Boolean(origin.selected && JSON.stringify(found)!==origin.original)
      if(found)el('select').value=found.id
      if(origin.conflict)status('','The saved action changed. Copy the draft JSON before choosing a saved action to reload.')
      else status('Latest project loaded. Preview again before applying.')
    }else if(found||data.actions.length){
      const current=found||data.actions[0]
      fill(current,current.id)
    }else freshDraft()
    state()
  }

  const revChanged=(revision,data)=>doc.revision!==revision||data.revision!==revision

  async function task(callback){
    if(!session||pending)return
    const origin=session
    pending=origin
    status()
    state()
    try { await callback(origin) }
    catch(error){ if(session===origin)status('',error.message) }
    finally{
      if(pending===origin)pending=null
      if(session===origin)state()
    }
  }

  function sync(){
    el('open').hidden=!(doc && mode==='photo')
    if(!session)return
    if(projectPrefix!==session.prefix||mode!=='photo'){
      el('dialog').close()
      return
    }
    if(session.revision!==doc.revision){
      discardPreview()
      status('Project changed. Load the latest revision before continuing.')
    }
    state()
  }

  function mount(){
    el('open').onclick=()=>{
      session={prefix:projectPrefix,actions:[],revision:null,dirty:false}
      freshDraft()
      $('#project-menu').hidePopover()
      el('dialog').showModal()
      task(origin=>readList(origin))
    }
    el('close').onclick=()=>el('dialog').close()
    el('dialog').addEventListener('close',()=>{ session=null;discardPreview(); el('open').focus() })
    el('latest').onclick=()=>task(origin=>readList(origin,origin.selected,true))
    el('new').onclick=freshDraft
    el('select').onchange=()=>{
      const selected=session?.actions.find(action=>action.id===el('select').value)
      if(selected)fill(selected,selected.id)
      else freshDraft()
    }
    el('form').addEventListener('input',markDirty)
    el('add').onclick=()=>{
      if(el('steps').children.length>=12)return
      const next=row({kind:'exposure',stops:0.5})
      el('steps').append(next)
      markDirty()
      next.querySelector('select').focus()
    }
    el('form').onsubmit=event=>{
      event.preventDefault()
      if(!synced())return
      const draft=definition()
      if(!draft)return
      task(async origin=>{
        await request(origin,origin.revision,{action:'save',definition:draft,replace:Boolean(origin.selected)})
        await reloadState()
        if(session!==origin)return
        await readList(origin,draft.id)
        status('Photo action saved.')
      })
    }
    el('remove').onclick=()=>task(async origin=>{
      if(!synced()||!origin.selected)return
      await request(origin,origin.revision,{action:'remove',id:origin.selected})
      await reloadState()
      if(session!==origin)return
      await readList(origin)
      status('Saved action removed. Undo restores it.')
    })
    el('target').onchange=()=>{discardPreview();state()}
    el('preview').onclick=()=>task(async origin=>{
      if(!synced()||origin.dirty||!origin.selected||!el('target').value)return
      discardPreview()
      const revision=origin.revision, id=origin.selected, target=el('target').value
      const before=await request(origin,revision,{action:'preview',id,target,view:'before'})
      const after=await request(origin,revision,{action:'preview',id,target,view:'result'})
      if(session!==origin || doc.revision!==revision || origin.selected!==id || el('target').value!==target || origin.dirty)return
      if([before,after].some(image=>image.type!=='image/png'||!image.size))throw Error('Photo action preview did not return PNG images.')
      preview={id,target,revision,before:URL.createObjectURL(before),after:URL.createObjectURL(after)}
      el('before').src=preview.before
      el('after').src=preview.after
      el('compare').hidden=false
      status('Review both images before applying.')
    })
    el('replay').onclick=()=>task(async origin=>{
      if(!preview||!synced()||preview.revision!==doc.revision)return
      const {id,target,revision}=preview
      await request(origin,revision,{action:'replay',id,target})
      discardPreview()
      await reloadState()
      if(session!==origin)return
      await readList(origin,id)
      status('Photo action applied. Undo restores the previous raster.')
    })
    el('export').onclick=()=>{
      const value=definition()
      if(value)el('transfer').value=JSON.stringify(value,null,2)
    }
    el('import').onclick=()=>{
      try {
        const value=JSON.parse(el('transfer').value)
        if(value.version!==1||typeof value.id!=='string'||typeof value.name!=='string'||
            !Array.isArray(value.steps)||!value.steps.length||value.steps.length>12||
            Object.keys(value).some(k=>!['version','id','name','steps'].includes(k))||
            value.steps.some(step=>{
              if(!step||!Object.hasOwn(kinds,step.kind))return true
              const key=kinds[step.kind][1]
              return (key&&!Number.isFinite(step[key]))||Object.keys(step).some(k=>k!=='kind'&&k!==key)
            }))throw Error('Choose an ordered version 1 Photo action definition.')
        fill(value,null)
        status('Portable definition loaded as a draft.')
      }catch(error){ status('',error.message) }
    }
  }

  return {markup,mount,sync}
})()
