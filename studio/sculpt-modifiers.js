/* global $, doc, jsonReply, mode, projectPrefix, reloadState */
const SculptModifiers=(()=>{
  const el=name=>$('#sculpt-modifiers-'+name)
  const fields=()=>el('form').elements
  const objects=()=>doc?.sculpt_scene?.objects ?? (doc?.sculpt?[{id:'object',name:'Mesh'}]:[])
  const name={subdivision:'Subdivision',bevel:'Bevel',boolean:'Boolean'}
  let session,record,edgePage,editing,pending,reviewed,proofURL

  function markup() {
    return `<dialog id="sculpt-modifiers-dialog" aria-labelledby="sculpt-modifiers-heading">
      <header class="line between"><h2 id="sculpt-modifiers-heading">Modifiers</h2><form method="dialog"><button type="submit">Close</button></form></header>
      <label>Object<select id="sculpt-modifiers-object"></select></label>
      <p id="sculpt-modifiers-counts"></p>
      <ol id="sculpt-modifiers-list" aria-label="Modifier stack"></ol>
      <form id="sculpt-modifiers-form">
        <div class="sculpt-component-fields">
          <label>Modifier ID<input name="id" maxlength="64" value="detail" required></label>
          <label>Effect<select name="kind"><option value="subdivision">Subdivision</option><option value="bevel">Bevel</option><option value="boolean">Boolean</option></select></label>
        </div>
        <div id="sculpt-modifiers-subdivision" class="sculpt-component-fields">
          <label>Levels<input type="number" name="levels" min="1" max="3" value="1"></label>
          <label><input name="smooth" type="checkbox" checked>Smooth positions</label>
        </div>
        <div id="sculpt-modifiers-bevel" class="sculpt-component-fields" hidden>
          <label>Input edge<select name="edge"></select></label>
          <label>Width<input name="width" type="number" min=".000001" step="any" value=".1"></label>
          <div class="sculpt-component-actions">
            <button type="button" id="sculpt-modifiers-edge-prev">Previous edges</button>
            <button type="button" id="sculpt-modifiers-edge-next">Next edges</button>
          </div>
        </div>
        <div id="sculpt-modifiers-boolean" class="sculpt-component-fields" hidden>
          <label>Mode<select name="mode"><option value="union">Union</option><option value="difference">Difference</option><option value="intersection">Intersection</option></select></label>
          <label>Operand<select name="operand"></select></label>
          <label>Material for operand faces<select name="material"></select></label>
          <label><input name="hideOperand" type="checkbox" checked>Hide operand in evaluated view</label>
        </div>
        <div class="sculpt-component-actions">
          <button type="submit" id="sculpt-modifiers-preview">Preview addition</button>
          <button type="button" id="sculpt-modifiers-reset" hidden>Cancel editing row</button>
        </div>
      </form>
      <section id="sculpt-modifiers-review" aria-label="Modifier preview" hidden>
        <img id="sculpt-modifiers-proof" alt="Wireframe of the evaluated Sculpt scene">
        <p id="sculpt-modifiers-preview-counts"></p>
        <button type="button" id="sculpt-modifiers-save">Save reviewed edit</button>
      </section>
      <p id="sculpt-modifiers-status" role="status"></p>
    </dialog>`
  }

  function clearProof() {
    reviewed=null
    if(proofURL) URL.revokeObjectURL(proofURL)
    proofURL=null
    el('proof').removeAttribute('src')
    el('review').hidden=true
  }

  function sync() {
    const available=mode==='sculpt' && objects().length>0
    el('open').hidden=!available
    if(!session) return
    if(!available || session.prefix!==projectPrefix) { el('dialog').close();return }
    if(record && record.revision!==doc.revision) {
      record=null
      edgePage=null
      editing=null
      clearProof()
      el('list').replaceChildren()
      el('counts').textContent=''
      el('status').textContent='Project changed. Reopen the modifier stack to continue.'
    }
    const kind=fields().kind.value
    for(const name of ['subdivision','bevel','boolean']) {
      el(name).hidden=kind!==name
      for(const field of el(name).querySelectorAll('input,select')) field.disabled=kind!==name || Boolean(pending)
    }
    el('object').disabled=Boolean(pending)
    fields().id.readOnly=Boolean(editing)
    el('reset').hidden=!editing
    el('preview').textContent=editing?'Preview update':'Preview addition'
    el('preview').disabled=Boolean(pending) || !record || (kind==='bevel' && !fields().edge.value) || (kind==='boolean' && !fields().operand.value)
    el('save').disabled=Boolean(pending) || !reviewed || reviewed.revision!==doc.revision
    el('edge-prev').disabled=Boolean(pending) || !edgePage || edgePage.offset===0
    el('edge-next').disabled=Boolean(pending) || !edgePage || edgePage.offset+32>=edgePage.total
    for(const button of el('list').querySelectorAll('button')) button.disabled=Boolean(pending)
  }

  function selectOptions(select,options,prefer) {
    const prior=prefer ?? select.value
    select.replaceChildren(...options.map(([label,value])=>new Option(label,value)))
    if(options.some(([,value])=>String(value)===prior)) select.value=prior
  }

  const counts=geometry=>geometry ? `${geometry.topology.vertices} vertices, ${geometry.topology.triangles} triangles` : 'unavailable'
  function setRecord(data) {
    record=data
    const review=data.review
    el('counts').textContent=`Base ${counts(review.base)} · Evaluated ${counts(review.evaluated)}`
    const button=(label,action)=>{
      const button=document.createElement('button')
      button.type='button'
      button.textContent=label
      button.addEventListener('click',action)
      return button
    }
    el('list').replaceChildren(...review.stack.map((modifier,index)=>{
      const row=document.createElement('li')
      const title=document.createElement('span')
      title.textContent=`${modifier.id} · ${name[modifier.effect.kind]}${modifier.enabled?'':' · Disabled'}`
      row.append(title)
      const operations=document.createElement('div')
      operations.className='sculpt-component-actions'
      operations.append(button('Edit settings',()=>startEdit(modifier)))
      operations.append(button(modifier.enabled?'Disable':'Enable',()=>preview({action:'enable',id:modifier.id,enabled:!modifier.enabled})))
      if(index>0) operations.append(button('Move up',()=>preview({action:'move',id:modifier.id,index:index-1})))
      if(index+1<review.stack.length) operations.append(button('Move down',()=>preview({action:'move',id:modifier.id,index:index+1})))
      if(index===0 && modifier.enabled) operations.append(button('Apply to base',()=>preview({action:'apply_first',id:modifier.id})))
      operations.append(button('Remove',()=>preview({action:'remove',id:modifier.id})))
      row.append(operations)
      return row
    }))
    selectOptions(fields().operand,objects().filter(object=>object.id!==review.target.object).map(object=>[object.name,object.id]))
    selectOptions(fields().material,(review.evaluated ?? review.base).materials.map(material=>[material,material]))
  }

  async function send(payload,revision) {
    if(!session || pending) return
    const scope=session
    pending=true
    sync()
    el('status').textContent='Working…'
    try {
      const response=await fetch(`${scope.prefix}/sculpt-modifiers?revision=${revision}`,{
        method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(payload),
      })
      if(response.status===409 && scope===session) await reloadState()
      const data=await jsonReply(response)
      if(scope!==session || doc.revision!==revision) return
      if(payload.action==='read') {
        setRecord(data)
        el('status').textContent=data.review.evaluation_error ?? ''
      } else if(payload.action==='edges') {
        edgePage=data.page
        const edge=editing?.effect.kind==='bevel'?JSON.stringify(editing.effect.edge):null
        selectOptions(fields().edge,data.page.items.map(item=>[`Edge ${item.id.join('–')}`,JSON.stringify(item.id)]),edge)
        el('status').textContent=data.page.total ? `${data.page.offset+1}–${data.page.offset+data.page.items.length} of ${data.page.total} edges.` : 'No edges available.'
      } else if(payload.action==='preview') {
        clearProof()
        proofURL=URL.createObjectURL(new Blob([Uint8Array.from(atob(data.wire_png),char=>char.charCodeAt(0))],{type:'image/png'}))
        el('proof').src=proofURL
        el('preview-counts').textContent=`Evaluated before ${counts(data.before.evaluated)} · After ${counts(data.review.evaluated)}`
        el('review').hidden=false
        reviewed={revision,edit:payload.edit}
        el('status').textContent='Preview ready.'
      } else {
        clearProof()
        editing=null
        edgePage=null
        await reloadState()
        if(scope!==session) return
        setRecord(data)
        fields().edge.replaceChildren()
        fields().kind.value='subdivision'
        el('status').textContent='Modifier edit saved.'
      }
    } catch(error) {
      if(scope===session) el('status').textContent=error.message
    } finally {
      pending=false
      sync()
    }
  }

  function preview(operation) {
    if(!record || pending) return
    clearProof()
    send({action:'preview',edit:{target:record.review.target,operation}},record.revision)
  }
  function edges(offset=0) {
    edgePage=null
    if(!record || fields().kind.value!=='bevel') { sync();return }
    const position=editing?record.review.stack.findIndex(modifier=>modifier.id===editing.id):record.review.stack.length
    send({action:'edges',object:record.review.target.object,position,offset},record.revision)
  }
  function startEdit(modifier) {
    editing=modifier
    clearProof()
    const effect=modifier.effect
    const input=fields()
    input.id.value=modifier.id
    input.kind.value=effect.kind
    if(effect.kind==='subdivision') { input.levels.value=effect.levels;input.smooth.checked=effect.smooth }
    if(effect.kind==='bevel') { input.width.value=effect.width;edges() }
    if(effect.kind==='boolean') { input.operand.value=effect.operand;input.mode.value=effect.mode;input.material.value=effect.material;input.hideOperand.checked=effect.hide_operand }
    sync()
  }

  function load() {
    record=null
    edgePage=null
    editing=null
    clearProof()
    el('form').reset()
    el('list').replaceChildren()
    el('counts').textContent=''
    send({action:'read',object:el('object').value},doc.revision)
  }

  function mount() {
    el('open').addEventListener('click',()=>{
      $('#project-menu').hidePopover()
      session={prefix:projectPrefix}
      selectOptions(el('object'),objects().map(object=>[object.name,object.id]),doc?.sculpt_scene?.active??'object')
      el('dialog').showModal()
      load()
    })
    el('dialog').addEventListener('close',()=>{session=null;clearProof();el('open').focus()})
    el('object').addEventListener('change',load)
    el('form').addEventListener('input',()=>{clearProof();sync()})
    fields().kind.addEventListener('change',()=>edges())
    el('edge-prev').addEventListener('click',()=>edges(edgePage.offset-32))
    el('edge-next').addEventListener('click',()=>edges(edgePage.offset+32))
    el('reset').addEventListener('click',()=>{editing=null;clearProof();el('form').reset();sync()})
    el('form').addEventListener('submit',event=>{
      event.preventDefault()
      const input=fields()
      const kind=input.kind.value
      const effect={kind}
      if(kind==='subdivision') Object.assign(effect,{levels:input.levels.valueAsNumber,smooth:input.smooth.checked})
      if(kind==='bevel' && edgePage && input.edge.value) Object.assign(effect,{edge:JSON.parse(input.edge.value),edge_asset:edgePage.target.base_asset,width:input.width.valueAsNumber})
      if(kind==='boolean') Object.assign(effect,{operand:input.operand.value,mode:input.mode.value,material:input.material.value,hide_operand:input.hideOperand.checked})
      preview({action:editing?'update':'add',modifier:{id:input.id.value,enabled:editing?.enabled??true,effect}})
    })
    el('save').addEventListener('click',()=>{if(reviewed?.revision===doc.revision) send({action:'apply',edit:reviewed.edit},reviewed.revision)})
  }
  return {markup,mount,sync}
})()
