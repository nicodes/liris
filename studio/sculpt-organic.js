/* global $, doc, jsonReply, mode, projectPrefix, reloadState */
const SculptOrganic=(()=>{
  const el=name=>$('#sculpt-organic-'+name)
  const fields=()=>el('fields').elements
  const objects=()=>doc?.sculpt_scene?.objects ?? (doc?.sculpt?[{id:'object',name:'Mesh'}]:[])
  let scope,record,preview,pending,points,pointer,imageURL

  function markup() {
    return `<dialog id="sculpt-organic-dialog" aria-labelledby="sculpt-organic-heading">
      <header class="line between"><h2 id="sculpt-organic-heading">Sculpt brushes</h2><form method="dialog"><button type="submit">Close</button></form></header>
      <form id="sculpt-organic-fields">
        <div class="sculpt-component-fields">
          <label>Object<select name="object"></select></label>
          <label>View<select name="view"><option value="front">Front</option><option value="right">Right</option><option value="three_quarter">Three quarter</option></select></label>
          <label>Brush<select name="brush"><option value="draw">Draw</option><option value="carve">Draw inward</option><option value="grab">Grab</option><option value="smooth">Smooth</option><option value="mask">Paint mask</option><option value="erase">Erase mask</option><option value="refine">Local refinement</option></select></label>
          <label>Radius<input type="number" name="radius" min="0.000000001" step="any" value="1" required></label>
          <label>Strength<input type="number" name="strength" min="0" max="1" step="any" value="0.45" required></label>
        </div>
        <fieldset class="sculpt-organic-symmetry"><legend>Symmetry around object origin</legend>
          <label><input type="checkbox" name="symmetryX">X</label><label><input type="checkbox" name="symmetryY">Y</label><label><input type="checkbox" name="symmetryZ">Z</label>
        </fieldset>
      </form>
      <img id="sculpt-organic-picture" alt="Editable Sculpt brush surface" tabindex="0" draggable="false">
      <p id="sculpt-organic-counts"></p>
      <div class="sculpt-component-actions">
        <button type="button" id="sculpt-organic-center">Try brush at center</button>
        <button type="button" id="sculpt-organic-save">Save reviewed edit</button>
        <button type="button" id="sculpt-organic-discard">Discard preview</button>
        <button type="button" id="sculpt-organic-recipe">Copy command recipe</button>
      </div>
      <ol id="sculpt-organic-strokes" aria-label="Saved brush strokes"></ol>
      <div class="sculpt-component-actions">
        <button type="button" id="sculpt-organic-mask-clear">Reset mask</button>
        <button type="button" id="sculpt-organic-clear">Clear strokes</button>
        <button type="button" id="sculpt-organic-bake">Bake strokes</button>
      </div>
      <p id="sculpt-organic-status" role="status"></p>
    </dialog>`
  }

  function setImage(encoded) {
    if(imageURL) URL.revokeObjectURL(imageURL)
    imageURL=encoded?URL.createObjectURL(new Blob([Uint8Array.from(atob(encoded),char=>char.charCodeAt(0))],{type:'image/png'})):null
    if(imageURL) el('picture').src=imageURL
    else el('picture').removeAttribute('src')
  }

  function sync() {
    const available=mode==='sculpt' && objects().length>0
    el('open').hidden=!available
    if(!scope) return
    if(!available || scope.prefix!==projectPrefix) {el('dialog').close();return}
    if(record && record.revision!==doc.revision) {
      record=null
      preview=null
      el('strokes').replaceChildren()
      setImage()
      el('status').textContent='Project changed. Choose the object again to load the current brush surface.'
    }
    for(const control of el('fields').querySelectorAll('input,select')) control.disabled=Boolean(pending)
    for(const button of el('strokes').querySelectorAll('button')) button.disabled=Boolean(pending) || Boolean(preview)
    el('center').disabled=Boolean(pending) || !record || Boolean(preview) || fields().brush.value==='grab'
    el('save').disabled=Boolean(pending) || !preview || preview.revision!==doc.revision
    el('discard').disabled=Boolean(pending) || !preview
    el('recipe').disabled=Boolean(pending) || !preview
    el('mask-clear').disabled=Boolean(pending) || !record?.review.masked_vertices || Boolean(preview)
    el('clear').disabled=Boolean(pending) || !record?.review.strokes.length || Boolean(preview)
    el('bake').disabled=Boolean(pending) || !record?.review.strokes.length || Boolean(preview)
    el('picture').classList.toggle('painting',Boolean(record) && !pending && !preview)
  }

  function showReview(review) {
    el('counts').textContent=`${review.base.topology.vertices} base vertices · ${review.evaluated.topology.vertices} brushed vertices · ${review.masked_vertices} masked`
  }

  function showSaved(data,initial=false) {
    record=data
    preview=null
    const review=data.review
    setImage(data.picture_png)
    showReview(review)
    if(initial) {
      const {min,max}=review.evaluated.bounds
      const span=Math.max(...min.map((low,index)=>max[index]-low))
      if(span>0) fields().radius.value=String(Number((span*0.22).toPrecision(3)))
    }
    const action=(label,execute)=>{
      const button=document.createElement('button')
      button.type='button'
      button.textContent=label
      button.addEventListener('click',execute)
      return button
    }
    el('strokes').replaceChildren(...review.strokes.map((stroke,index)=>{
      const row=document.createElement('li')
      const title=document.createElement('span')
      title.textContent=`${stroke.id} · ${stroke.profile.brush.kind} · ${stroke.samples.length} samples`
      const tools=document.createElement('div')
      tools.className='sculpt-component-actions'
      const label=document.createElement('label')
      const amount=document.createElement('input')
      amount.type='number'
      amount.min='0'
      amount.max='1'
      amount.step='any'
      amount.value=stroke.profile.strength
      label.append(document.createTextNode('Strength '),amount)
      tools.append(label,action('Preview strength',()=>{
        if(!amount.reportValidity()) return
        stage({action:'replace',stroke:{...stroke,profile:{...stroke.profile,strength:amount.valueAsNumber}}})
      }))
      if(index>0) tools.append(action('Move up',()=>stage({action:'move',id:stroke.id,index:index-1})))
      if(index+1<review.strokes.length) tools.append(action('Move down',()=>stage({action:'move',id:stroke.id,index:index+1})))
      tools.append(action('Remove',()=>stage({action:'remove',id:stroke.id})))
      row.append(title,tools)
      return row
    }))
  }

  async function send(payload,revision,targetScope) {
    const response=await fetch(`${targetScope.prefix}/sculpt-organic?revision=${revision}`,{
      method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(payload),
    })
    if(response.status===409 && scope===targetScope) await reloadState()
    return jsonReply(response)
  }

  async function load(initial=false) {
    if(!scope || pending) return
    const active=scope
    const revision=doc.revision
    const {object,view}=fields()
    pending=true
    el('status').textContent='Loading brush surface…'
    sync()
    try {
      const data=await send({action:'read',object:object.value,view:view.value,picture:true},revision,active)
      if(active!==scope || doc.revision!==revision) return
      showSaved(data,initial)
      el('status').textContent=''
    } catch(error) {
      if(active===scope) el('status').textContent=error.message
    } finally {pending=false;sync()}
  }

  async function previewEdit(edit,revision,active) {
    const data=await send({action:'preview',edit,view:fields().view.value},revision,active)
    if(active!==scope || doc.revision!==revision) return
    preview={edit,revision}
    setImage(data.picture_png)
    showReview(data.review)
    el('status').textContent='Brush preview ready.'
  }

  async function stage(operation) {
    if(!record || pending || preview) return
    const active=scope
    pending=true
    el('status').textContent='Preparing preview…'
    sync()
    try {
      await previewEdit({target:record.review.target,operation},record.revision,active)
    } catch(error) {if(active===scope) el('status').textContent=error.message}
    finally {pending=false;sync()}
  }

  function profile() {
    const f=fields()
    const brush={kind:f.brush.value}
    if(brush.kind==='carve') {brush.kind='draw';brush.inward=true}
    if(brush.kind==='draw' && !brush.inward) brush.inward=false
    if(brush.kind==='erase') {brush.kind='mask';brush.erase=true}
    if(brush.kind==='mask' && !brush.erase) brush.erase=false
    if(brush.kind==='grab') brush.offset=[0,0,0]
    return {radius:f.radius.valueAsNumber,strength:f.strength.valueAsNumber,symmetry:[f.symmetryX.checked,f.symmetryY.checked,f.symmetryZ.checked],brush}
  }

  async function capture(samples) {
    if(!record || pending || preview || !el('fields').reportValidity() || !samples.length) return
    const active=scope
    const revision=record.revision
    pending=true
    el('status').textContent='Resolving brush gesture…'
    sync()
    try {
      const id='stroke-'+crypto.randomUUID().slice(0,12)
      const gesture={id,profile:profile(),view:fields().view.value,samples}
      const data=await send({action:'capture',target:record.review.target,gesture},revision,active)
      if(scope!==active || doc.revision!==revision) return
      await previewEdit(data.edit,revision,active)
    } catch(error) {if(active===scope) el('status').textContent=error.message}
    finally {pending=false;sync()}
  }

  function sample(event) {
    const area=el('picture').getBoundingClientRect()
    const clamp=value=>Math.max(0,Math.min(1,value))
    return {position:[clamp((event.clientX-area.left)/area.width),clamp((event.clientY-area.top)/area.height)],
            pressure_bp:Math.round(clamp(event.pointerType==='mouse' || !event.pressure ? 0.75 : event.pressure)*10000)}
  }

  async function save() {
    if(!preview || pending) return
    const active=scope
    const reviewed=preview
    pending=true
    sync()
    try {
      await send({action:'apply',edit:reviewed.edit},reviewed.revision,active)
      if(scope!==active) return
      preview=null
      record=null
      await reloadState()
    } catch(error) {if(scope===active) el('status').textContent=error.message}
    finally {pending=false;sync()}
    if(scope===active && !preview) {
      await load()
      if(record) el('status').textContent='Brush edit saved.'
    }
  }

  function mount() {
    el('open').addEventListener('click',()=>{
      $('#project-menu').hidePopover()
      scope={prefix:projectPrefix}
      record=null
      preview=null
      setImage()
      el('fields').reset()
      el('strokes').replaceChildren()
      el('counts').textContent=''
      const list=objects()
      fields().object.replaceChildren(...list.map(item=>new Option(item.name,item.id)))
      fields().object.value=doc?.sculpt_scene?.active??list[0].id
      el('dialog').showModal()
      load(true)
    })
    el('dialog').addEventListener('close',()=>{scope=null;pointer=null;points=null;setImage();el('open').focus()})
    fields().view.addEventListener('change',()=>load())
    fields().object.addEventListener('change',()=>load(true))
    fields().brush.addEventListener('change',sync)
    el('fields').addEventListener('submit',event=>event.preventDefault())
    el('picture').addEventListener('pointerdown',event=>{
      if(pending || !record || preview || pointer!==null && pointer!==undefined) return
      event.preventDefault()
      pointer=event.pointerId
      points=[sample(event)]
      event.currentTarget.setPointerCapture(pointer)
    })
    el('picture').addEventListener('pointermove',event=>{
      if(event.pointerId!==pointer || !points || points.length>=95) return
      const next=sample(event)
      const previous=points.at(-1)
      if(Math.hypot(next.position[0]-previous.position[0],next.position[1]-previous.position[1])>0.01) points.push(next)
    })
    el('picture').addEventListener('pointerup',event=>{
      if(event.pointerId!==pointer || !points) return
      const collected=points
      pointer=null
      points=null
      const end=sample(event)
      if(collected.length>1 || fields().brush.value==='grab') collected.push(end)
      capture(collected)
    })
    el('picture').addEventListener('pointercancel',()=>{pointer=null;points=null})
    el('center').addEventListener('click',()=>capture([{position:[0.5,0.5],pressure_bp:7500}]))
    el('mask-clear').addEventListener('click',()=>stage({action:'add',stroke:{
      id:'mask-reset-'+crypto.randomUUID().slice(0,8),profile:{radius:1,strength:1,brush:{kind:'reset_mask'}},
      samples:[{point:[0,0,0],pressure_bp:10000}],
    }}))
    el('clear').addEventListener('click',()=>stage({action:'clear'}))
    el('bake').addEventListener('click',()=>stage({action:'bake'}))
    el('save').addEventListener('click',save)
    el('discard').addEventListener('click',()=>load())
    el('recipe').addEventListener('click',async()=>{
      if(!preview) return
      try {await navigator.clipboard.writeText(JSON.stringify(preview.edit,null,2));el('status').textContent='Command recipe copied.'}
      catch(error) {el('status').textContent=error.message}
    })
  }

  return {markup,mount,sync}
})()
