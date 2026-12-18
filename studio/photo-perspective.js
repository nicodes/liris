/* global $, apply, busy, doc, focusControl, jsonReply, mode, projectPrefix, reloadState, request */
const PhotoPerspective = (() => {
  const labels = ['Top left', 'Top right', 'Bottom right', 'Bottom left']
  const limit = 65536
  const element = name => $('#photo-perspective-' + name)
  const field = (index, axis) => element(`corner-${index}-${axis}`)
  let session, working = false, drag

  function markup() {
    return `<dialog id="photo-perspective-dialog" aria-labelledby="photo-perspective-title">
      <header><h2 id="photo-perspective-title" tabindex="-1">Perspective crop</h2>
        <button id="photo-perspective-close" type="button">Close</button></header>
      <p id="photo-perspective-status" role="status"></p>
      <p id="photo-perspective-error" role="alert"></p>
      <button id="photo-perspective-review" type="button" hidden>Review latest image</button>
      <form id="photo-perspective-form">
        <fieldset id="photo-perspective-fields" disabled>
          <svg id="photo-perspective-source" role="img" aria-label="Drag any corner or enter its pixel coordinates below">
            <image></image><polygon></polygon>
            ${labels.map((label,index)=>`<circle aria-hidden="true" data-corner="${index}"><title>${label}</title></circle>`).join('')}
          </svg>
          <div class="photo-perspective-corners">
            ${labels.map((label,index)=>`<fieldset><legend>${label}</legend>
              <label>X<input id="photo-perspective-corner-${index}-x" type="number" min="-${limit}" max="${limit}" step="any" required></label>
              <label>Y<input id="photo-perspective-corner-${index}-y" type="number" min="-${limit}" max="${limit}" step="any" required></label>
            </fieldset>`).join('')}
          </div>
          <div class="photo-perspective-options">
            <label>Output width<input id="photo-perspective-width" type="number" min="1" max="16384" step="1" placeholder="Auto"></label>
            <label>Output height<input id="photo-perspective-height" type="number" min="1" max="16384" step="1" placeholder="Auto"></label>
            <label>Interpolation<select id="photo-perspective-interpolation">
              <option value="bicubic">Bicubic</option><option value="bilinear">Bilinear</option><option value="nearest">Nearest</option>
            </select></label>
          </div>
        </fieldset>
        <div id="photo-perspective-result" hidden>
          <p id="photo-perspective-result-size"></p>
          <img id="photo-perspective-output" alt="Rectified image preview">
        </div>
        <div class="png-actions">
          <button id="photo-perspective-preview" type="submit" disabled>Preview crop</button>
          <button id="photo-perspective-apply" type="button" class="cta" disabled>Apply crop</button>
        </div>
      </form>
    </dialog>`
  }

  const stale = () => session?.source && (session.conflict || session.source.revision !== doc?.revision)
  const write = (id, value) => { element(id).textContent = value }
  function options() {
    const result = {corners:labels.map((_,index)=>[field(index,'x').valueAsNumber, field(index,'y').valueAsNumber]),
      interpolation:element('interpolation').value}
    for (const axis of ['width','height']) if (element(axis).value) result[axis]=element(axis).valueAsNumber
    return result
  }
  const change = crop => ({op:'edit_photo_dimensions',edit:{action:'perspective_crop',crop}})

  function disposeResult() {
    if (session?.previewUrl) URL.revokeObjectURL(session.previewUrl)
    if (session) { session.previewUrl=null; session.signature=null }
    element('output').removeAttribute('src')
    element('result').hidden=true
  }

  function draw() {
    if (!session?.source?.can_edit_pixels) return
    const svg=element('source'), {width,height}=session.source
    const points=options().corners
    const paddingX=width*.1, paddingY=height*.1
    svg.setAttribute('viewBox',[-paddingX,-paddingY,width+2*paddingX,height+2*paddingY].join(' '))
    svg.querySelector('polygon').setAttribute('points',points.every(pair=>pair.every(Number.isFinite))?points.map(pair=>pair.join(',')).join(' '):'')
    svg.querySelectorAll('circle').forEach((handle,index)=>{
      const [x,y]=points[index]
      handle.style.display=Number.isFinite(x)&&Number.isFinite(y)?'':'none'
      handle.setAttribute('cx',Number.isFinite(x)?x:0)
      handle.setAttribute('cy',Number.isFinite(y)?y:0)
      handle.setAttribute('r',Math.max(width,height)/65)
    })
  }

  function sync() {
    element('open').hidden=mode!=='photo'
    const dialog=element('dialog')
    if (!dialog.open) return
    if (mode!=='photo') { dialog.close(); return }
    const changed=stale(), disabled=!session?.source?.can_edit_pixels || working || changed
    element('fields').disabled=Boolean(disabled)
    element('preview').disabled=Boolean(disabled)
    element('apply').disabled=Boolean(disabled || session?.signature!==JSON.stringify(options()))
    element('close').disabled=working
    element('review').hidden=Boolean(session?.source) && !changed
    element('review').disabled=working
    if (changed) {
      disposeResult()
      write('status','The project changed. Review the current image before applying a crop.')
    }
  }

  async function post(path, body) {
    const response=await fetch(projectPrefix+path,{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(body)})
    if(response.status===409 && session) session.conflict=true
    if(!response.ok) await jsonReply(response)
    return response
  }

  async function load() {
    const current=session
    if (!current || working) return
    working=true
    disposeResult()
    write('status','Loading image…')
    write('error','')
    sync()
    try {
      await reloadState()
      const source=await request(`${projectPrefix}/photo-dimensions?revision=${doc.revision}`)
      if (current!==session) return
      const previous=current.source
      current.source=source
      current.conflict=false
      if (!source.can_edit_pixels) {
        write('status','Perspective crop requires one unlocked, unmasked full-canvas 8-bit raster.')
        return
      }
      if(!previous || previous.width!==source.width || previous.height!==source.height) {
        const {width,height}=source
        const corners=[[0,0],[width,0],[width,height],[0,height]]
        corners.forEach(([x,y],index)=>{ field(index,'x').value=x; field(index,'y').value=y })
      }
      const response=await fetch(`${projectPrefix}/export.png?revision=${source.revision}`)
      if (response.status===409) current.conflict=true
      if (!response.ok) await jsonReply(response)
      const blob=await response.blob()
      if(current!==session) return
      if (current.sourceUrl) URL.revokeObjectURL(current.sourceUrl)
      current.sourceUrl=URL.createObjectURL(blob)
      const image=element('source').querySelector('image')
      image.setAttribute('href',current.sourceUrl)
      image.setAttribute('width',source.width)
      image.setAttribute('height',source.height)
      draw()
      write('status','')
    } catch(error) {
      if(current===session) { write('status',''); write('error',error.message) }
    } finally {
      working=false
      sync()
    }
  }

  function changed() {
    disposeResult()
    write('error','')
    draw()
    sync()
  }

  async function preview() {
    const current=session
    if (!current || element('preview').disabled || busy) return
    const crop=options(), revision=current.source.revision
    working=true
    disposeResult()
    write('error','')
    write('status','Rendering crop…')
    sync()
    try {
      const report=await (await post('/preview-edit',{revision,change:change(crop)})).json()
      const png=await (await post('/photo-perspective-preview.png',{revision,crop})).blob()
      if(current!==session || stale()) return
      current.previewUrl=URL.createObjectURL(png)
      current.signature=JSON.stringify(crop)
      element('output').src=current.previewUrl
      element('result').hidden=false
      const tags=[report.mirrored?'Mirrored winding':'',report.outside_source?'Transparent outside the source':''].filter(Boolean)
      write('result-size',[`${report.width} × ${report.height} px`,...tags].join(' · '))
      write('status','')
    } catch(error) {
      if(current===session) { write('status',''); write('error',error.message) }
    } finally {
      working=false
      sync()
    }
  }

  function bind() {
    const dialog=element('dialog'), svg=element('source')
    element('open').addEventListener('click',()=>{
      if (mode!=='photo' || busy || working) return
      const menu=$('#project-menu')
      if (menu.matches(':popover-open')) menu.hidePopover()
      session={}
      element('form').reset()
      dialog.showModal()
      focusControl(element('title'))
      void load()
    })
    element('close').addEventListener('click',()=>dialog.close())
    dialog.addEventListener('cancel',event=>{if(working) event.preventDefault()})
    dialog.addEventListener('close',()=>{
      disposeResult()
      if (session?.sourceUrl) URL.revokeObjectURL(session.sourceUrl)
      svg.querySelector('image').removeAttribute('href')
      session=null
      drag=null
      focusControl($('.project-name'))
    })
    element('review').addEventListener('click',load)
    element('form').addEventListener('input',changed)
    element('form').addEventListener('submit',event=>{event.preventDefault(); void preview()})
    element('apply').addEventListener('click',async()=>{
      if(element('apply').disabled || busy || !session) return
      const current=session, revision=current.source.revision
      working=true
      sync()
      try {
        const saved=await apply([change(options())],revision,message=>{
          current.conflict=/revision conflict/i.test(message)
          write('error',message)
        })
        if (saved) dialog.close()
      } finally {
        working=false
        sync()
      }
    })
    svg.addEventListener('pointerdown',event=>{
      const handle=event.target.closest('[data-corner]')
      if(!handle || element('fields').disabled || event.button!==0) return
      const index=Number(handle.dataset.corner)
      drag={id:event.pointerId,index,initial:options().corners[index]}
      svg.setPointerCapture(event.pointerId)
      event.preventDefault()
    })
    const move=(index, point)=>{
      for(const [axis,value] of [['x',point[0]],['y',point[1]]])
        field(index,axis).value=Math.min(limit,Math.max(-limit,Math.round(value*100)/100))
      changed()
    }
    svg.addEventListener('pointermove',event=>{
      if(drag?.id!==event.pointerId) return
      const matrix=svg.getScreenCTM()
      if (!matrix) return
      const point=new DOMPoint(event.clientX,event.clientY).matrixTransform(matrix.inverse())
      move(drag.index,[point.x,point.y])
    })
    svg.addEventListener('pointerup',event=>{if(drag?.id===event.pointerId) drag=null})
    svg.addEventListener('pointercancel',event=>{
      if(drag?.id!==event.pointerId) return
      move(drag.index,drag.initial)
      drag=null
    })
  }

  return {markup,bind,sync}
})()
