const SculptTexturePicks=(()=>{
  const field=id=>document.querySelector('#sculpt-pick-'+id)
  const channelNames={'base-color':'Color',roughness:'Roughness',metallic:'Metallic'}
  let hooks,pending,view

  function markup() {
    return `<section id="sculpt-pick-panel" aria-label="Texture layer picker" hidden>
      <div class="sculpt-layer-actions">
        <button type="button" id="sculpt-pick-read">List layers at cursor</button>
        <button type="button" id="sculpt-pick-top" disabled>Pick top layer</button>
      </div>
      <p id="sculpt-pick-status" role="status"></p>
      <ul id="sculpt-pick-layers" aria-label="Contributing texture layers"></ul>
    </section>`
  }

  function blocked({editor,texture}) {
    return !editor || !texture || editor.create || editor.working || editor.stroke || editor.layerDraft
  }

  function clear() {
    pending?.controller.abort()
    pending=view=undefined
    field('layers').replaceChildren()
    field('status').textContent=''
  }

  function valid(query,current=hooks.context()) {
    return current.project===query.project && current.revision===query.revision &&
      current.editor===query.editor && current.editor?.channel===query.channel && current.editor.picking &&
      !blocked(current)
  }

  function sync() {
    const current=hooks.context(), active=Boolean(current.editor?.picking), disabled=Boolean(blocked(current))
    field('tool').disabled=disabled
    field('tool').setAttribute('aria-pressed',String(active))
    field('panel').hidden=!active
    if (pending && !valid(pending,current) || view && !valid(view,current)) clear()
    field('read').disabled=disabled || Boolean(pending)
    field('top').disabled=disabled || Boolean(pending) || !view?.rows.length
    for (const button of field('layers').querySelectorAll('button')) button.disabled=disabled || Boolean(pending)
  }

  function toggle() {
    const current=hooks.context()
    if (blocked(current)) return
    current.editor.picking=!current.editor.picking
    if (current.editor.picking) current.editor.point ??= [current.texture.width/2,current.texture.height/2]
    clear()
    hooks.changed()
  }

  function leave(editor) {
    if (!editor?.picking) return
    editor.picking=false
    clear()
  }

  function drawList(rows,point) {
    field('layers').replaceChildren(...rows.map(row=>{
      const item=document.createElement('li'), button=document.createElement('button')
      button.type='button'
      button.dataset.pickLayer=row.layer
      button.textContent=`${row.name} · ${row.channels.map(channel=>channelNames[channel]).join(', ')}`
      button.setAttribute('aria-label',`Pick ${row.name} (${row.layer}) · ${row.channels.map(channel=>channelNames[channel]).join(', ')}`)
      item.append(button)
      return item
    }))
    field('status').textContent=rows.length?
      `${rows.length} contributing ${rows.length===1?'layer':'layers'} at ${point.join(', ')}.`:
      `No layer contributes at ${point.join(', ')} in this channel.`
  }

  async function lookup(point,pick=false,layer) {
    const current=hooks.context()
    if (blocked(current) || !current.editor.picking) return
    const editor=current.editor, {width,height}=current.texture
    const pixel=point.map((value,i)=>Math.min((i===0?width:height)-1,Math.max(0,Math.floor(value))))
    if (pick && (!view || !valid(view,current))) return
    if (!pick) clear()
    if (pending) return
    const channels=[editor.channel==='color'?'base-color':editor.channel]
    const spec={material:editor.material,tile:editor.tile,pixel,channels}
    const controller=new AbortController()
    const query=pending={editor,channel:editor.channel,project:current.project,revision:current.revision,controller}
    field('status').textContent=pick?'Picking texture layer…':'Checking texture layers…'
    sync()
    try {
      const response=await fetch(query.project+'/sculpt-texture-layers-at',{
        method:'POST',headers:{'Content-Type':'application/json'},signal:controller.signal,
        body:JSON.stringify({revision:query.revision,spec,pick,layer})
      })
      const result=await response.json()
      if (pending!==query || !valid(query)) return
      if (!response.ok) {
        if (response.status===409) clear()
        throw Error(result.error || 'The layer lookup failed.')
      }
      if (result.revision!==query.revision) return
      if (pick) {
        const hit=result.layers.find(row=>row.layer===result.layer)
        if (!hit || !hooks.select(editor,hit.layer)) return
        field('status').textContent=`Selected ${hit.name} at ${pixel.join(', ')}.`
      } else {
        view={...query,pixel,rows:result.layers}
        drawList(result.layers,pixel)
      }
    } catch (error) {
      if (valid(query) && (!controller.signal.aborted || !pending)) field('status').textContent=error.message
    } finally {
      if (pending===query) pending=undefined
      sync()
    }
  }

  function setup(api) {
    hooks=api
    field('tool').addEventListener('click',toggle)
    field('read').addEventListener('click',()=>{
      const {editor,texture}=hooks.context()
      if (editor && texture) lookup(editor.point ?? [texture.width/2,texture.height/2])
    })
    field('top').addEventListener('click',()=>{if(view) lookup(view.pixel,true)})
    field('layers').addEventListener('click',event=>{
      const button=event.target.closest('button[data-pick-layer]')
      if (view && button) lookup(view.pixel,true,button.dataset.pickLayer)
    })
  }

  return {markup,setup,sync,toggle,leave,lookup}
})()
