/* global $, doc, jsonReply, projectPrefix, reloadState */
const ProductInsertStudio=(()=>{
  const el=name=>$('#product-insert-'+name)
  let projectList=[],sourceRevision,review,program,pending=false
  const projectKey=item=>item.id || '--primary'

  function markup(){
    return `<details id="product-insert-panel" hidden>
      <summary>Sculpt product inserts</summary>
      <form id="product-insert-view" class="episode-actions">
        <label>Sculpt project<select name="source" required></select></label>
        <label>Saved camera<select name="camera" required></select></label>
        <label>Source label<input name="label" maxlength="160" required></label>
        <label>Appearance<select name="view"><option value="material">Material</option><option value="shaded">Shaded</option><option value="color">Color</option></select></label>
        <label>Width<input name="width" type="number" min="16" max="1920" step="1" value="640" required></label>
        <label>Height<input name="height" type="number" min="16" max="1080" step="1" value="480" required></label>
        <button type="submit">Preview Sculpt view</button>
      </form>
      <p id="product-insert-status" role="status"></p>
      <figure id="product-insert-preview" hidden>
        <img id="product-insert-picture" alt="Transparent product view from the selected Sculpt camera">
        <label><input type="checkbox" id="product-insert-contrast"> Use light background</label>
      </figure>
      <form id="product-insert-place" class="episode-actions">
        <label>Insert ID<input name="id" maxlength="96" required></label>
        <label>First episode frame<input name="start" type="number" min="0" step="1" value="0" required></label>
        <label>End frame (exclusive)<input name="end" type="number" min="1" step="1" required></label>
        <button type="submit" disabled>Approve and place</button>
      </form>
      <form id="product-insert-refresh" class="episode-actions" hidden>
        <label>Existing insert<select name="id" required></select></label>
        <button type="submit" disabled>Approve and refresh selected insert</button>
      </form>
    </details>`
  }

  function controls(){
    const ready=Boolean(review && review.revision===doc.revision && !pending)
    el('place').querySelector('button').disabled=!ready
    el('refresh').querySelector('button').disabled=!ready || !el('refresh').elements.id.value
    el('view').querySelector('button').disabled=pending || sourceRevision===undefined
  }

  function invalidate(){
    review=undefined
    el('preview').hidden=true
    el('picture').removeAttribute('src')
    controls()
  }

  async function selectSource(){
    if(pending)return
    const fields=el('view').elements,source=projectList.find(item=>projectKey(item)===fields.source.value)
    sourceRevision=undefined
    invalidate()
    fields.camera.replaceChildren()
    if(!source)return
    pending=true
    el('status').textContent='Reading saved cameras…'
    controls()
    try{
      const state=await jsonReply(await fetch(`${source.url}state`))
      if(fields.source.value!==projectKey(source) || !el('panel').open)return
      sourceRevision=state.revision
      fields.camera.replaceChildren(...(state.sculpt_cameras||[]).map(item=>new Option(item.name,item.name)))
      fields.label.value=source.name.replace(/[\\/:]/g,' ').trim() || 'Sculpt source'
      el('status').textContent=fields.camera.options.length?`Source revision ${sourceRevision}`:'This project has no saved Sculpt cameras.'
      if(!fields.camera.options.length)sourceRevision=undefined
    }catch(error){el('status').textContent=error.message}
    finally{pending=false;controls()}
  }

  async function projects(){
    if(pending)return
    try{
      projectList=await jsonReply(await fetch('/projects'))
      const select=el('view').elements.source
      select.replaceChildren(new Option('Choose a Studio project','--'),...projectList.map(item=>new Option(item.name,projectKey(item))))
      select.options[0].disabled=true
    }catch(error){el('status').textContent=error.message}
  }

  async function post(operation){
    if(pending || sourceRevision===undefined || !el('panel').open)return
    const prefix=projectPrefix,revision=doc.revision,fields=el('view').elements
    const selected=fields.source.value
    const payload={source_project:selected==='--primary'?'':selected,source_revision:sourceRevision,operation}
    pending=true
    controls()
    el('status').textContent='Rendering the saved camera…'
    try{
      const response=await fetch(`${prefix}/product-insert?revision=${revision}`,{
        method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(payload),
      })
      if(response.status===409)await reloadState()
      const result=await jsonReply(response)
      if(prefix!==projectPrefix || !el('panel').open)return
      if(operation.action==='preview'){
        if(fields.source.value!==selected || doc.revision!==revision)return
        review={revision,approval:result.approval,render:operation.render}
        el('picture').src=`data:image/png;base64,${result.png}`
        el('preview').hidden=false
        el('status').textContent=`${result.insert.camera} · ${result.insert.projection} · source revision ${result.source_revision}`
      }else{
        invalidate()
        await reloadState()
        el('status').textContent=operation.action==='refresh'?'Selected insert refreshed.':'Product insert placed.'
      }
    }catch(error){invalidate();el('status').textContent=error.message}
    finally{pending=false;controls()}
  }

  function sync(approved){
    program=approved
    el('panel').hidden=!program
    if(!program){el('panel').open=false;invalidate();return}
    const place=el('place').elements
    place.start.max=program.frame_count-1;place.end.max=program.frame_count
    if(!place.end.value)place.end.value=Math.min(48,program.frame_count)
    const list=el('refresh').elements.id,old=list.value
    const products=(doc.episode?.graphics||[]).filter(item=>item.spec.content.kind==='product')
    list.replaceChildren(...products.map(item=>new Option(item.spec.id,item.spec.id)))
    if(products.some(item=>item.spec.id===old))list.value=old
    el('refresh').hidden=!products.length
    if(review && review.revision!==doc.revision)invalidate()
    controls()
  }

  function mount(){
    el('panel').addEventListener('toggle',()=>{
      if(el('panel').open){sourceRevision=undefined;invalidate();projects()}
      else invalidate()
    })
    el('view').elements.source.onchange=selectSource
    el('view').oninput=invalidate
    el('view').onsubmit=event=>{
      event.preventDefault()
      const fields=event.currentTarget.elements
      const render={source_label:fields.label.value,camera:fields.camera.value,view:fields.view.value,width:fields.width.valueAsNumber,height:fields.height.valueAsNumber}
      post({action:'preview',render})
    }
    el('place').onsubmit=event=>{
      event.preventDefault()
      if(!review || review.revision!==doc.revision)return
      const fields=event.currentTarget.elements
      post({action:'place',render:review.render,approval:review.approval,placement:{id:fields.id.value,
        anchor:{kind:'output',start_frame:fields.start.valueAsNumber,end_frame:fields.end.valueAsNumber}}})
    }
    el('refresh').onsubmit=event=>{
      event.preventDefault()
      if(!review || review.revision!==doc.revision)return
      post({action:'refresh',render:review.render,approval:review.approval,id:event.currentTarget.elements.id.value})
    }
    el('contrast').onchange=()=>el('preview').classList.toggle('light',el('contrast').checked)
  }

  return {markup,mount,sync}
})()
