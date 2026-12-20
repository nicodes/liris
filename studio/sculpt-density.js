/* global $, doc, jsonReply, mode, projectPrefix, reloadState */
const SculptDensity=(()=>{
  const el=name=>$('#sculpt-density-'+name)
  const fields=()=>el('form').elements
  let scope,controller,review

  function markup() {
    return `<dialog id="sculpt-density-dialog" aria-labelledby="sculpt-density-heading">
      <header class="line between"><h2 id="sculpt-density-heading">Import dense OBJ</h2><form method="dialog"><button type="submit">Close</button></form></header>
      <form id="sculpt-density-form">
        <label>OBJ file<input type="file" name="file" accept=".obj,text/plain" required></label>
        <div class="sculpt-component-fields">
          <label>Object ID<input name="id" maxlength="64" required value="dense-mesh"></label>
          <label>Object name<input name="name" maxlength="128" required value="Dense mesh"></label>
          <label>Memory budget (MiB)<input type="number" name="memory" min="32" max="256" value="224" required></label>
        </div>
        <div class="sculpt-component-actions">
          <button type="submit" id="sculpt-density-check">Preflight</button>
          <button type="button" id="sculpt-density-save" disabled>Import reviewed mesh</button>
          <button type="button" id="sculpt-density-cancel" disabled>Cancel operation</button>
        </div>
      </form>
      <dl id="sculpt-density-estimate" hidden></dl>
      <p id="sculpt-density-status" role="status"></p>
    </dialog>`
  }

  function sync() {
    el('open').hidden=mode!=='sculpt'
    if(!scope) return
    if(mode!=='sculpt' || scope.prefix!==projectPrefix) {
      el('dialog').close()
      return
    }
    const pending=Boolean(controller)
    const fieldsList=el('form').querySelectorAll('input')
    for(const input of fieldsList) input.disabled=pending
    el('check').disabled=pending || !fields().file.files.length
    el('save').disabled=pending || !review || !review.estimate.can_prepare || review.revision!==doc.revision
    el('cancel').disabled=!pending
  }

  function showEstimate(estimate) {
    const mib=bytes=>`${(bytes/(1024*1024)).toFixed(1)} MiB`
    const rows=[
      ['Source positions',estimate.positions.toLocaleString()],
      ['Triangles after tessellation',estimate.triangles.toLocaleString()],
      ['Renderable vertex ceiling',estimate.maximum_render_vertices.toLocaleString()],
      ['Estimated mesh asset',mib(estimate.estimated_mesh_asset_bytes)],
      ['Estimated working storage',mib(estimate.estimated_working_bytes)],
      ['Selected budget',mib(estimate.requested_memory_bytes)],
    ]
    el('estimate').replaceChildren(...rows.flatMap(([label,value])=>{
      const dt=document.createElement('dt')
      const dd=document.createElement('dd')
      dt.textContent=label
      dd.textContent=value
      return [dt,dd]
    }))
    el('estimate').hidden=false
  }

  async function execute(saving) {
    if(!scope || controller || !el('form').reportValidity()) return
    const active=scope
    const revision=doc.revision
    const input=fields()
    const file=input.file.files[0]
    const memory=input.memory.value
    if(!file || (saving && (review?.revision!==revision || review.file!==file || review.memory!==memory))) return
    const query=new URLSearchParams({revision,memory})
    if(saving) {
      query.set('id',input.id.value)
      query.set('name',input.name.value)
      query.set('sha256',review.estimate.source_sha256)
    }
    const request=new AbortController()
    controller=request
    el('status').textContent=saving?'Preparing editable geometry…':'Counting OBJ records…'
    sync()
    try {
      const endpoint=saving?'sculpt-density-import':'sculpt-density-preflight'
      const response=await fetch(`${active.prefix}/${endpoint}?${query}`,{
        method:'POST',headers:{'Content-Type':'text/plain'},body:file,signal:request.signal,
      })
      if(response.status===409 && active===scope) {
        review=null
        await reloadState()
      }
      const data=await jsonReply(response)
      if(active!==scope) return
      showEstimate(data.estimate)
      if(saving) {
        review=null
        await reloadState()
        el('status').textContent=`Imported ${data.object.name} with ${data.object.vertices.toLocaleString()} vertices and ${data.object.triangles.toLocaleString()} triangles.`
      } else {
        review={file,memory,revision,estimate:data.estimate}
        el('status').textContent=data.estimate.can_prepare?'Ready to validate and import the mesh.':data.estimate.reasons.join(' ')
      }
    } catch(error) {
      if(active!==scope) return
      if(request.signal.aborted) {
        review=null
        el('status').textContent='Cancellation requested. Preflight again before retrying.'
        if(saving) await reloadState()
      } else el('status').textContent=error.message
    } finally {
      if(controller===request) controller=null
      sync()
    }
  }

  function mount() {
    el('open').addEventListener('click',()=>{
      $('#project-menu').hidePopover()
      scope={prefix:projectPrefix}
      review=null
      el('form').reset()
      el('estimate').hidden=true
      el('status').textContent=''
      el('dialog').showModal()
      sync()
    })
    el('dialog').addEventListener('close',()=>{
      scope=null
      controller?.abort()
      el('open').focus()
    })
    el('form').addEventListener('submit',event=>{event.preventDefault();execute(false)})
    el('save').addEventListener('click',()=>execute(true))
    el('cancel').addEventListener('click',()=>controller?.abort())
    for(const field of [fields().file,fields().memory]) field.addEventListener('input',()=>{
      review=null
      el('estimate').hidden=true
      el('status').textContent=''
      sync()
    })
  }
  return {markup,mount,sync}
})()
