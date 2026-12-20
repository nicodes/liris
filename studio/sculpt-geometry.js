/* global $, doc, jsonReply, mode, projectPrefix, reloadState */
const SculptGeometry = (() => {
  const el = name => $('#sculpt-geometry-' + name)
  const inputs = {
    vase_profile: {height:'length', radius:'length', wall:'length'},
    radial_flutes: {count:'count', depth:'ratio', seed:'seed'},
    revolve: {sides:'count', rings:'count'},
  }
  const titles = {vase_profile:'Vase profile', radial_flutes:'Radial flutes', revolve:'Revolve'}
  const ranges = {
    length:{min:.0001,max:100000,step:'any'},
    ratio:{min:0,max:1,step:'any'},
    count:{min:0,max:65535,step:1},
    seed:{min:0,max:4294967295,step:1},
  }
  let session, pending, loaded, graph, proof, review, graphChanged
  let selected
  const objects = () => doc?.sculpt_scene?.objects ?? (doc?.sculpt ? [{id:'object',name:'Mesh'}] : [])
  const node = (tag,text) => {
    const item = document.createElement(tag)
    if (text !== undefined) item.textContent = text
    return item
  }

  function markup() {
    return `<dialog id="sculpt-geometry-dialog" aria-labelledby="sculpt-geometry-title">
      <header class="line between"><h2 id="sculpt-geometry-title">Geometry nodes</h2>
        <form method="dialog"><button type="submit">Close</button></form>
      </header>
      <label>Object<select id="sculpt-geometry-object" aria-label="Geometry object"></select></label>
      <form id="sculpt-geometry-form">
        <fieldset id="sculpt-geometry-fields">
          <div id="sculpt-geometry-create" class="sculpt-geometry-fields">
            <label>Object ID<input name="id" value="vase" maxlength="64" required></label>
            <label>Object name<input name="name" value="Fluted vase" maxlength="128" required></label>
          </div>
          <div id="sculpt-geometry-parameters" class="sculpt-geometry-fields"></div>
          <details id="sculpt-geometry-nodes"><summary>Graph nodes</summary>
            <ol id="sculpt-geometry-graph"></ol>
            <button id="sculpt-geometry-prune" type="button" hidden>Remove disconnected nodes</button>
          </details>
        </fieldset>
        <div class="sculpt-geometry-actions">
          <button id="sculpt-geometry-preview" type="submit">Preview geometry</button>
          <button id="sculpt-geometry-apply" type="button">Apply geometry</button>
          <button id="sculpt-geometry-detach" type="button">Detach nodes</button>
          <button id="sculpt-geometry-refresh" type="button" hidden>Read latest revision</button>
          <button id="sculpt-geometry-reload-saved" type="button" hidden>Load saved graph</button>
        </div>
      </form>
      <p id="sculpt-geometry-status" role="status"></p>
      <img id="sculpt-geometry-proof" alt="Native preview of the proposed Sculpt geometry" hidden>
      <p id="sculpt-geometry-details"></p>
    </dialog>`
  }

  function status(message = '') { el('status').textContent = message }

  function clearProof() {
    proof = undefined
    el('proof').hidden = true
    el('proof').removeAttribute('src')
    el('details').textContent = ''
  }

  function buttons() {
    const stale = Boolean(loaded && loaded.revision !== doc.revision)
    const sculpt = loaded?.geometry
    const ready = Boolean(graph && loaded && !stale && !pending && (!sculpt || sculpt.current))
    el('fields').disabled = !ready
    el('preview').disabled = !ready
    el('apply').disabled = !ready || !proof
    el('detach').hidden = !sculpt?.graph
    el('detach').disabled = Boolean(!sculpt?.graph || pending || stale)
    el('refresh').hidden = !stale
    el('refresh').disabled = Boolean(pending)
    el('reload-saved').hidden = !review || stale
    el('reload-saved').disabled = Boolean(pending)
    el('object').disabled = Boolean(pending)
  }

  function changed(isGraph = false) {
    graphChanged ||= isGraph
    clearProof()
    buttons()
  }

  function reachable() {
    const result = new Set()
    let target = graph?.output
    while (target && !result.has(target)) {
      result.add(target)
      target = graph.nodes.find(item=>item.id===target)?.effect.profile
    }
    return result
  }

  function pruneControl() {
    const used = reachable()
    el('prune').hidden = !graph?.nodes.some(item=>!used.has(item.id))
  }

  function showCreation() {
    const form = el('form').elements
    el('create').hidden = Boolean(selected)
    form.id.disabled = form.name.disabled = Boolean(selected)
  }

  function field(text,input) {
    const label = node('label',text)
    label.append(input)
    return label
  }

  function number(value, type, update) {
    const input = node('input')
    Object.assign(input,{type:'number',value,required:true,...ranges[type]})
    input.addEventListener('input',()=>{
      update(input.valueAsNumber)
      changed(input.closest('#sculpt-geometry-graph') !== null)
    })
    return input
  }

  function inputControl(effect, name, type) {
    const container = node('div')
    const parameter = id => graph.parameters.find(parameter=>parameter.id===id)?.value?.value
    const select = node('select')
    const value = effect[name]
    select.replaceChildren(new Option('Fixed value',''),...graph.parameters
      .filter(item=>item.value.type===type).map(item=>new Option(item.label,item.id)))
    select.value = value.kind === 'parameter' ? value.id : ''
    const fixed = number(value.kind === 'value' ? value.value.value : parameter(value.id),type,
      value=>{effect[name].value.value=value})
    fixed.hidden = Boolean(select.value)
    fixed.disabled = Boolean(select.value)
    container.append(field(name.replaceAll('_',' '),select),field('Fixed value',fixed))
    fixed.parentElement.hidden = fixed.hidden
    select.addEventListener('change',()=>{
      if (select.value) effect[name] = {kind:'parameter',id:select.value}
      else {
        const current = effect[name]
        const saved = current.kind === 'parameter' ? parameter(current.id) : current.value.value
        effect[name] = {kind:'value',value:{type,value:saved}}
        fixed.value = saved
      }
      fixed.hidden = fixed.disabled = Boolean(select.value)
      fixed.parentElement.hidden = fixed.hidden
      changed(true)
    })
    return container
  }

  function showGraph() {
    const list = el('graph')
    list.replaceChildren()
    el('parameters').replaceChildren()
    pruneControl()
    if (!graph) return
    for (const parameter of graph.parameters) {
      const input = number(parameter.value.value,parameter.value.type,value=>{parameter.value.value=value})
      el('parameters').append(field(parameter.label,input))
    }
    for (const item of graph.nodes) {
      const effect = item.effect
      const holder = node('li')
      holder.append(node('strong',`${titles[effect.kind]} · ${item.id}`))
      if (effect.profile !== undefined) {
        const sources = graph.nodes.filter(other=>other.effect.kind === 'vase_profile'
          || (effect.kind === 'revolve' && other.effect.kind === 'radial_flutes'))
        const select = node('select')
        select.replaceChildren(...sources.map(other=>new Option(other.id,other.id)))
        select.value = effect.profile
        select.addEventListener('change',()=>{
          effect.profile=select.value
          pruneControl()
          changed(true)
        })
        holder.append(field('Profile input',select))
      }
      for (const [name,type] of Object.entries(inputs[effect.kind])) holder.append(inputControl(effect,name,type))
      list.append(holder)
    }
  }

  function selectOptions() {
    const items = objects()
    const select = el('object')
    select.replaceChildren(new Option('New fluted vase',''),...items.map(item=>new Option(item.name,item.id)))
    if (items.some(item=>item.id===selected)) select.value = selected
    else selected = ''
  }

  function brief(item) {
    const dimensions = item.bounds.max.map((value,index)=>Number((value-item.bounds.min[index]).toPrecision(4)))
    return `${item.vertices} vertices · ${item.triangles} triangles · ${dimensions.join(' × ')} m`
  }

  async function request(input,revision,done) {
    if (!session || pending) return
    const origin = session
    const controller = new AbortController()
    pending = controller
    buttons()
    try {
      const response = await fetch(`${origin.prefix}/sculpt-geometry?revision=${revision}`,{
        method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(input),signal:controller.signal,
      })
      if (response.status===409) await reloadState()
      const data = await jsonReply(response)
      if (session !== origin || pending !== controller) return
      await done(data)
    } catch (error) {
      if (session === origin && pending === controller) {
        clearProof()
        status(error.message)
      }
    } finally {
      if (pending === controller) {
        pending = null
        buttons()
      }
    }
  }

  function read(keep = false) {
    if (!session || pending) return
    clearProof()
    selectOptions()
    const revision = doc.revision
    const previous = loaded
    request({action:'read',object:selected || null},revision,data=>{
      if (revision !== doc.revision) return
      const item = selected ? data.geometry : null
      const current = item?.graph ?? (selected ? null : data.template)
      const same = previous?.geometry?.asset === item?.asset
        && JSON.stringify(previous?.geometry?.graph) === JSON.stringify(item?.graph)
      loaded = {revision:data.revision,geometry:item}
      review = keep && graph && !same
      if (!keep || !graph) {
        graph = current ? structuredClone(current) : null
        graphChanged = false
      } else if (review) {
        graphChanged = true
      }
      showCreation()
      el('parameters').hidden = el('nodes').hidden = !graph
      showGraph()
      if (review) status('Saved geometry changed. Preview your pending graph against the latest mesh, or load the saved graph.')
      else if (!selected) status('Create an editable fluted vase.')
      else if (!item?.graph) status('The selected object has no geometry nodes.')
      else if (!item.current) status('The base mesh was edited directly. Undo the mesh edits or detach the nodes.')
      else status(brief(item))
    })
  }

  function edit() {
    const fields = el('form').elements
    if (!selected) return {action:'create',id:fields.id.value.trim(),name:fields.name.value.trim(),graph}
    const saved = loaded.geometry
    const target = {object:selected,expected_asset:saved.asset}
    if (graphChanged) return {action:'replace_graph',...target,graph}
    const values = Object.fromEntries(graph.parameters
      .filter(item=>item.value.value !== saved.graph.parameters.find(before=>before.id===item.id)?.value.value)
      .map(item=>[item.id,item.value]))
    if (!Object.keys(values).length) throw Error('Change a named parameter or a node input before previewing the edit.')
    return {action:'parameters',...target,values}
  }

  function preview(event) {
    event.preventDefault()
    if (!loaded || loaded.revision !== doc.revision) return
    try {
      const candidate = edit()
      request({action:'preview',edit:candidate},loaded.revision,data=>{
        if (data.revision !== doc.revision) return
        proof = JSON.stringify(candidate)
        review = false
        el('proof').src = `data:image/png;base64,${data.png}`
        el('proof').hidden = false
        el('details').textContent = brief(data.geometry)
        status('Preview ready.')
      })
    } catch (error) { status(error.message) }
  }

  function apply(change) {
    if (!loaded || loaded.revision !== doc.revision) return
    const origin = session
    request({action:'apply',edit:change},loaded.revision,async data=>{
      await reloadState()
      if (session !== origin) return
      const item = data.geometry
      selected = item.object
      loaded = {revision:data.revision,geometry:item}
      graph = item.graph ? structuredClone(item.graph) : null
      graphChanged = false
      review = false
      clearProof()
      selectOptions()
      showCreation()
      el('parameters').hidden = el('nodes').hidden = !graph
      showGraph()
      status(change.action === 'detach' ? 'Geometry nodes detached. The mesh remains editable.' : `Geometry saved. ${brief(item)}`)
    })
  }

  function mount() {
    el('open').addEventListener('click',()=>{
      session = {prefix:projectPrefix}
      loaded = graph = proof = review = null
      graphChanged = false
      el('form').reset()
      selected = doc.sculpt_scene?.active ?? (doc.sculpt ? 'object' : '')
      el('dialog').showModal()
      read()
    })
    el('dialog').addEventListener('close',()=>{
      pending?.abort()
      pending = null
      session = null
      clearProof()
      status()
    })
    el('object').addEventListener('change',()=>{
      selected = el('object').value
      read()
    })
    el('refresh').addEventListener('click',()=>read(true))
    el('reload-saved').addEventListener('click',()=>read())
    el('prune').addEventListener('click',()=>{
      if (!graph) return
      const used = reachable()
      graph.nodes = graph.nodes.filter(item=>used.has(item.id))
      showGraph()
      changed(true)
    })
    el('create').addEventListener('input',()=>changed())
    el('form').addEventListener('submit',preview)
    el('apply').addEventListener('click',()=>{if (proof) apply(JSON.parse(proof))})
    el('detach').addEventListener('click',()=>{
      const saved = loaded?.geometry
      if (saved?.graph) apply({action:'detach',object:saved.object,expected_asset:saved.asset})
    })
  }

  function sync() {
    if (!session) return
    if (mode !== 'sculpt' || projectPrefix !== session.prefix) {
      el('dialog').close()
      return
    }
    if (loaded && loaded.revision !== doc.revision) {
      clearProof()
      status('Project changed. Read the latest revision to compare your pending geometry.')
    }
    buttons()
  }

  return {markup,mount,sync}
})()
