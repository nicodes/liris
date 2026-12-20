/* global $, doc, jsonReply, mode, projectPrefix, reloadState */
const SculptComponents = (() => {
  const el = name => $('#sculpt-components-' + name)
  const kind = {move_vertices:'vertices',extrude_face:'faces',bevel_edge:'edges'}
  const pageSize = 16
  let session, result, selection, reviewed, pending, proofURL
  const title = item => item.kind === 'edge' ? `Edge ${item.id.join('–')}` : `${item.kind === 'vertex' ? 'Vertex' : 'Face'} ${item.id}`
  const objects = () => doc?.sculpt_scene?.objects ?? (doc?.sculpt ? [{id:'object',name:'Mesh'}] : [])
  const fields = () => el('form').elements

  function markup() {
    return `<dialog id="sculpt-components-dialog" aria-labelledby="sculpt-components-heading">
      <header class="line between"><h2 id="sculpt-components-heading">Mesh components</h2><form method="dialog"><button type="submit">Close</button></form></header>
      <form id="sculpt-components-form">
        <div class="sculpt-component-fields">
          <label>Object<select name="object"></select></label>
          <label>Operation<select name="operation"><option value="move_vertices">Move vertices</option><option value="extrude_face">Extrude face</option><option value="bevel_edge">Bevel edge</option></select></label>
          <div id="sculpt-components-offsets" class="sculpt-component-fields">
            <label>X offset<input type="number" name="x" value="0.1" step="any"></label>
            <label>Y offset<input type="number" name="y" value="0" step="any"></label>
            <label>Z offset<input type="number" name="z" value="0" step="any"></label>
          </div>
          <label id="sculpt-components-distance-field" hidden><span id="sculpt-components-distance-name">Distance</span><input type="number" name="distance" value="0.1" step="any"></label>
        </div>
        <fieldset><legend>Component IDs</legend>
          <div id="sculpt-components-items"></div>
          <div class="sculpt-component-actions">
            <button type="button" id="sculpt-components-previous">Previous</button><button type="button" id="sculpt-components-next">Next</button>
            <p id="sculpt-components-range"></p>
          </div>
        </fieldset>
        <div class="sculpt-component-actions">
          <button type="button" id="sculpt-components-reload">Load components</button>
          <button type="submit" id="sculpt-components-preview">Preview edit</button>
          <button type="button" id="sculpt-components-apply">Apply edit</button>
        </div>
      </form>
      <div id="sculpt-components-result" hidden>
        <img id="sculpt-components-proof" alt="Wireframe of the edited Sculpt scene">
        <p id="sculpt-components-counts"></p>
        <ul id="sculpt-components-materials" aria-label="Material assignments"></ul>
      </div>
      <p id="sculpt-components-status" role="status"></p>
    </dialog>`
  }

  function clearProof() {
    reviewed = null
    if (proofURL) URL.revokeObjectURL(proofURL)
    proofURL = null
    el('proof').removeAttribute('src')
    el('result').hidden = true
  }

  function sync() {
    const available = mode === 'sculpt' && objects().length > 0
    el('open').hidden = !available
    if (!session) return
    if (!available || session.prefix !== projectPrefix) {
      el('dialog').close()
      return
    }
    const list = objects()
    const previous = fields().object.value
    const expected = JSON.stringify(list.map(item => [item.id,item.name]))
    if (fields().object.dataset.options !== expected) {
      fields().object.replaceChildren(...list.map(item => new Option(item.name,item.id)))
      fields().object.value = list.some(item => item.id === previous) ? previous : (doc?.sculpt_scene?.active || list[0].id)
      fields().object.dataset.options = expected
    }
    if (result && result.revision !== doc.revision) {
      result = null
      selection.clear()
      clearProof()
      updatePage()
      el('status').textContent = 'Project changed. Load the current components to continue.'
    }
    const movement = fields().operation.value === 'move_vertices'
    el('offsets').hidden = !movement
    el('distance-field').hidden = movement
    el('distance-name').textContent = fields().operation.value === 'bevel_edge' ? 'Width' : 'Distance'
    fields().object.disabled = Boolean(pending)
    fields().operation.disabled = Boolean(pending)
    el('reload').disabled = Boolean(pending)
    el('preview').disabled = Boolean(pending) || !result || !selection.size
    el('apply').disabled = Boolean(pending) || !reviewed || reviewed.revision !== doc.revision
    el('previous').disabled = Boolean(pending) || !result || result.page.offset === 0
    el('next').disabled = Boolean(pending) || !result || result.page.offset + pageSize >= result.page.total
  }

  function updatePage() {
    const page = result?.page
    const current = page?.items ?? []
    el('range').textContent = page && page.total ? `${page.offset+1}–${page.offset+current.length} of ${page.total}` : ''
    el('items').replaceChildren(...current.map(item => {
      const option = document.createElement('label')
      const input = document.createElement('input')
      const id = JSON.stringify(item.id)
      input.type = item.kind === 'vertex' ? 'checkbox' : 'radio'
      input.name = 'component'
      input.checked = selection.has(id)
      input.addEventListener('change', () => {
        if (input.type === 'radio') selection.clear()
        if (input.checked) selection.set(id,item.id)
        else selection.delete(id)
        clearProof()
        sync()
      })
      const label = title(item) + (item.material ? ` · ${item.material}` : '')
      option.append(input,document.createTextNode(label))
      if (item.position) option.title = item.position.join(', ')
      if (item.faces) option.title = `Faces ${item.faces.join(', ')}`
      return option
    }))
  }

  async function send(payload,revision) {
    const scope = session
    pending = true
    sync()
    el('status').textContent = 'Working…'
    try {
      const response = await fetch(`${scope.prefix}/sculpt-components?revision=${revision}`,{
        method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(payload),
      })
      if (response.status === 409 && scope === session) await reloadState()
      const data = await jsonReply(response)
      if (scope !== session || doc.revision !== revision) return
      if (payload.action === 'read') {
        result = data
        updatePage()
        el('status').textContent = `${data.page.topology.vertices} vertices, ${data.page.topology.edges} edges, ${data.page.topology.faces} faces.`
      } else if (payload.action === 'preview') {
        clearProof()
        proofURL=URL.createObjectURL(new Blob([Uint8Array.from(atob(data.wire_png),char=>char.charCodeAt(0))],{type:'image/png'}))
        const {before,after,materials,created_vertices,affected_faces} = data.report
        el('proof').src = proofURL
        el('counts').textContent = `${before.vertices} → ${after.vertices} vertices · ${before.faces} → ${after.faces} faces · ${before.triangles} → ${after.triangles} triangles. ${after.watertight ? 'Watertight edges.' : `${after.boundary_edges} boundary edges.`}`
        el('materials').replaceChildren(...materials.map(material => {
          const li=document.createElement('li')
          li.textContent=`${material.material}: ${material.before_triangles} → ${material.after_triangles} triangles`
          return li
        }))
        el('result').hidden=false
        reviewed={revision,edit:payload.edit}
        el('status').textContent = `Preview ready. ${created_vertices.length} new vertices and ${affected_faces.length} affected faces.`
      } else {
        clearProof()
        result=null
        selection.clear()
        updatePage()
        await reloadState()
        if (scope === session) el('status').textContent = 'Mesh edit saved. Load the current components to make another edit.'
      }
    } catch (error) {
      if (scope === session) el('status').textContent=error.message
    } finally {
      pending=false
      sync()
    }
  }

  function load(offset=0) {
    if (!session || pending) return
    clearProof()
    const input=fields()
    send({action:'read',object:input.object.value,kind:kind[input.operation.value],offset,limit:pageSize},doc.revision)
  }

  function mount() {
    el('open').addEventListener('click',()=>{
      $('#project-menu').hidePopover()
      session={prefix:projectPrefix}
      result=null
      selection=new Map()
      fields().object.dataset.options=''
      el('form').reset()
      el('status').textContent=''
      clearProof()
      updatePage()
      el('dialog').showModal()
      sync()
      load()
    })
    el('dialog').addEventListener('close',()=>{
      session=null
      clearProof()
      el('open').focus()
    })
    for (const field of [fields().object,fields().operation]) field.addEventListener('change',()=>{
      result=null
      selection.clear()
      updatePage()
      load()
    })
    for (const field of [fields().x,fields().y,fields().z,fields().distance]) field.addEventListener('input',()=>{
      clearProof()
      sync()
    })
    el('reload').addEventListener('click',()=>load())
    el('previous').addEventListener('click',()=>load(result.page.offset-pageSize))
    el('next').addEventListener('click',()=>load(result.page.offset+pageSize))
    el('form').addEventListener('submit',event=>{
      event.preventDefault()
      if (pending || !result || !selection.size) return
      const input=fields()
      const ids=[...selection.values()]
      const action=input.operation.value
      const operation={action}
      if (action==='move_vertices') Object.assign(operation,{ids,offset:[input.x.valueAsNumber,input.y.valueAsNumber,input.z.valueAsNumber]})
      if (action==='extrude_face') Object.assign(operation,{face:ids[0],distance:input.distance.valueAsNumber})
      if (action==='bevel_edge') Object.assign(operation,{edge:ids[0],width:input.distance.valueAsNumber})
      send({action:'preview',edit:{target:result.page.target,operation}},result.revision)
    })
    el('apply').addEventListener('click',()=>{
      if (!pending && reviewed?.revision === doc.revision) send({action:'apply',edit:reviewed.edit},reviewed.revision)
    })
  }
  return {markup,mount,sync}
})()
