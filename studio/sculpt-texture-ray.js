const SculptTextureRay=(()=>{
  const field=id=>document.querySelector('#sculpt-ray-'+id)
  const names={'base-color':'Color',roughness:'Roughness',metallic:'Metallic'}
  let host, enabled=false, cursor=[.5,.5], pending, review

  function panel() {
    return `<section id="sculpt-ray-panel" aria-label="Projected texture layers" hidden>
      <button type="button" id="sculpt-ray-top" disabled>Pick top layer</button>
      <p id="sculpt-ray-status" role="status"></p>
      <ul id="sculpt-ray-layers" aria-label="Contributing texture layers"></ul>
    </section>`
  }

  function reset() {
    pending?.controller.abort()
    pending=review=undefined
    field('status').textContent=''
    field('layers').replaceChildren()
  }

  function valid(query) {
    return enabled && host.eligible() && host.project()===query.project &&
      host.revision()===query.revision && host.frame()?.key===query.key
  }

  function sync() {
    if (!host) return
    const allowed=host.eligible()
    if (!allowed && enabled) {
      enabled=false
      reset()
    }
    if ((review && !valid(review)) || (pending && !valid(pending))) reset()
    field('tool').disabled=!allowed
    field('tool').setAttribute('aria-pressed',String(enabled))
    field('panel').hidden=!enabled
    field('marker').hidden=!enabled
    field('marker').style.left=100*cursor[0]+'%'
    field('marker').style.top=100*cursor[1]+'%'
    field('top').disabled=Boolean(pending || !review?.report.layers.length)
    for (const button of field('layers').querySelectorAll('button')) button.disabled=Boolean(pending)
    if (enabled && !pending && !review && !field('status').textContent)
      field('status').textContent=host.frame()?'Click the mesh, or use arrows and Space to pick.':'Waiting for the native mesh preview…'
    else if (enabled && !pending && !review && host.frame() &&
             field('status').textContent==='Waiting for the native mesh preview…')
      field('status').textContent='Click the mesh, or use arrows and Space to pick.'
  }

  function toggle() {
    if (!host.eligible()) return
    enabled=!enabled
    cursor=[.5,.5]
    reset()
    sync()
    host.render()
    if (enabled) host.viewport.focus({preventScroll:true})
  }

  async function lookup(pick=false,layer) {
    const frame=host.frame()
    if (!enabled || !host.eligible() || !frame) {
      if (enabled) field('status').textContent='Wait for the current native mesh preview.'
      return
    }
    if (pick && (!review || !valid(review))) return
    if (!pick) reset()
    if (pending) return
    const spec=pick?review.spec:{render:frame.render,point:[frame.render.width*cursor[0],frame.render.height*cursor[1]]}
    const controller=new AbortController()
    const query=pending={key:frame.key,project:host.project(),revision:host.revision(),spec,controller}
    field('status').textContent=pick?'Picking texture layer…':'Checking the visible triangle…'
    sync()
    try {
      const response=await fetch(query.project+'/sculpt-texture-ray',{
        method:'POST',headers:{'Content-Type':'application/json'},signal:controller.signal,
        body:JSON.stringify({revision:query.revision,spec,pick,layer})
      })
      const report=await response.json()
      if (pending!==query || !valid(query)) return
      if (!response.ok) throw Error(response.status===409?'The project changed. Pick again after the preview refreshes.':
        report.error || 'Projected texture lookup failed.')
      if (report.revision!==query.revision) return
      if (pick) {
        const chosen=report.layers.find(row=>row.layer===report.layer)
        if (!chosen || !host.open(report.hit,chosen)) return
        enabled=false
        reset()
        host.render()
        return
      }
      review={...query,report}
      const hit=report.hit
      field('status').textContent=report.status==='miss'?'No mesh surface at this point.':
        report.status==='unusable_uv'?`${hit.material} · No usable UV on the visible triangle.`:
        report.status==='untextured'?`${hit.material} · Tile ${hit.tile} has no editable texture.`:
        `${hit.material} · Tile ${hit.tile} · Pixel ${hit.pixel.join(', ')} · ${report.layers.length} contributing ${report.layers.length===1?'layer':'layers'}`
      field('layers').replaceChildren(...report.layers.map(row=>{
        const item=document.createElement('li'), button=document.createElement('button')
        button.type='button'
        button.dataset.rayLayer=row.layer
        button.textContent=`${row.name} · ${row.channels.map(channel=>names[channel]).join(', ')}`
        button.setAttribute('aria-label',`Pick ${row.name} (${row.layer})`)
        item.append(button)
        return item
      }))
    } catch (error) {
      if (!controller.signal.aborted && valid(query)) field('status').textContent=error.message
    } finally {
      if (pending===query) pending=undefined
      sync()
    }
  }

  function pointer(event) {
    if (!enabled || event.button!==0) return false
    const box=host.viewport.getBoundingClientRect()
    if (!box.width || !box.height) return true
    cursor=[(event.clientX-box.left)/box.width,(event.clientY-box.top)/box.height]
      .map(value=>Math.max(0,Math.min(1-Number.EPSILON,value)))
    host.viewport.focus({preventScroll:true})
    lookup()
    return true
  }

  function key(event) {
    if (event.key.toLowerCase()==='r' && host.eligible()) {
      toggle()
      return true
    }
    if (!enabled) return false
    if (event.key==='Escape') {
      toggle()
      return true
    }
    const delta={ArrowLeft:[-1,0],ArrowRight:[1,0],ArrowUp:[0,-1],ArrowDown:[0,1]}[event.key]
    if (delta) {
      const frame=host.frame()
      if (frame) {
        const size=[frame.render.width,frame.render.height], step=event.shiftKey?10:1
        cursor=cursor.map((value,i)=>Math.max(.5/size[i],Math.min(1-.5/size[i],value+delta[i]*step/size[i])))
        reset()
        sync()
      }
      return true
    }
    if (event.key===' ' || event.key==='Enter') {
      lookup()
      return true
    }
    return false
  }

  function setup(api) {
    host=api
    field('tool').addEventListener('click',toggle)
    field('top').addEventListener('click',()=>lookup(true))
    field('layers').addEventListener('click',event=>{
      const button=event.target.closest('button[data-ray-layer]')
      if (button) lookup(true,button.dataset.rayLayer)
    })
  }

  return {panel,setup,sync,pointer,key,active:()=>enabled}
})()
