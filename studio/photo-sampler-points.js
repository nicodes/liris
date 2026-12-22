const PhotoSamplerPoints = (() => {
  const el = id => $('#photo-sampler-' + id)
  const maxPoints = 10
  let session, pinnedRoot

  function markup() {
    return `<dialog id="photo-sampler-dialog" aria-labelledby="photo-sampler-title">
      <header class="between"><h2 id="photo-sampler-title">Color samplers</h2>
        <button type="button" id="photo-sampler-close">Close</button></header>
      <p>Save points on the composite. Coordinates start at the top left of the canvas. The markers are Studio guides. Readouts use rendered RGBA8, so low-alpha color can be quantized.</p>
      <svg id="photo-sampler-map" aria-hidden="true" viewBox="0 0 320 112"></svg>
      <label class="photo-sampler-check"><input type="checkbox" id="photo-sampler-pins"> Show markers on the artwork</label>
      <label>Sample size<select id="photo-sampler-size">
        ${[1,3,5,11,31,51,101].map(n=>`<option value="${n}">${n===1?'Single pixel':n+' × '+n+' pixels'}</option>`).join('')}
      </select></label>
      <p id="photo-sampler-status" role="status"></p>
      <ol id="photo-sampler-rows" aria-label="Saved sampler readouts"></ol>
      <form id="photo-sampler-form">
        <fieldset id="photo-sampler-fields">
          <legend>Sampler position</legend>
          <label>Sampler<select id="photo-sampler-choice"></select></label>
          <div class="photo-sampler-position">
            <label>X coordinate<input type="number" id="photo-sampler-x" min="0" step="any" aria-describedby="photo-sampler-bounds" required></label>
            <label>Y coordinate<input type="number" id="photo-sampler-y" min="0" step="any" aria-describedby="photo-sampler-bounds" required></label>
          </div>
          <p id="photo-sampler-bounds"></p>
          <div class="cluster">
            <button id="photo-sampler-save" type="submit" class="cta">Add sampler</button>
            <button id="photo-sampler-delete" type="button">Delete sampler</button>
            <button id="photo-sampler-clear" type="button">Clear all</button>
          </div>
        </fieldset>
      </form>
    </dialog>`
  }

  function canvas() {
    return doc && [doc.width,doc.height]
  }

  function active() {
    const dimensions=canvas()
    return mode==='photo' && dimensions?.every(n=>Number.isInteger(n) && n>=1 && n<=16384)
      && dimensions[0]*dimensions[1]<=9000000
      && !doc.artboards && !doc.timeline && !doc.episode && !doc.publication && !doc.docs && !doc.pdf && !doc.sculpt
  }

  function points() {
    return doc?.photo_sampler_points ?? []
  }

  function inside(point) {
    const [w,h]=canvas()
    return point.pixel[0]<w && point.pixel[1]<h
  }

  function marker(x,y,number,unit,selected=false) {
    const node=svgEl('g',{transform:`translate(${x} ${y}) scale(${unit})`,'data-sampler-number':number,
      class:selected?'photo-sampler-marker selected':'photo-sampler-marker'})
    node.append(svgEl('circle',{r:7}),svgEl('path',{d:'M-10 0H10 M0 -10V10'}))
    const label=svgEl('text',{x:9,y:-7})
    if (number) label.textContent=number
    node.append(label)
    return node
  }

  function dimensionsInMap() {
    const [w,h]=canvas(), scale=Math.min(280/w,88/h)
    return {x:(320-w*scale)/2,y:(112-h*scale)/2,w:w*scale,h:h*scale,scale}
  }

  function map() {
    const svg=el('map')
    const area=dimensionsInMap()
    const picture=svgEl('rect',{x:area.x,y:area.y,width:area.w,height:area.h,class:'photo-sampler-frame'})
    const marks=points().flatMap((point,index)=>inside(point) ? [marker(
      area.x+(point.pixel[0]+.5)*area.scale,area.y+(point.pixel[1]+.5)*area.scale,
      index+1,.7,point.id===el('choice').value)] : [])
    const x=el('x').valueAsNumber,y=el('y').valueAsNumber
    const [w,h]=canvas()
    if (x>=0 && y>=0 && x<w && y<h) {
      marks.push(marker(area.x+(Math.floor(x)+.5)*area.scale,area.y+(Math.floor(y)+.5)*area.scale,0,.85,true))
    }
    svg.replaceChildren(picture,...marks)
  }

  function draw() {
    const overlay=el('overlay')
    if (!overlay) return
    overlay.replaceChildren()
    if (!active() || pinnedRoot!==projectPrefix) return
    const [width,height]=canvas(), size=$('#sheet').getBoundingClientRect().width
    if (!(size>0)) return
    overlay.setAttribute('viewBox',`0 0 ${width} ${height}`)
    overlay.append(...points().flatMap((point,index)=>inside(point) ? [marker(
      point.pixel[0]+.5,point.pixel[1]+.5,index+1,width/size)] : []))
  }

  function guard(target) {
    return session===target && el('dialog').open && active() && target.root===projectPrefix
  }

  function syncFields() {
    if (!session) return
    const id=el('choice').value
    const [width,height]=canvas()
    for (const [axis,limit] of [['x',width],['y',height]]) {
      const input=el(axis)
      input.setCustomValidity(input.valueAsNumber>=limit
        ? `Use a value below ${limit} for ${axis.toUpperCase()}.` : '')
    }
    el('fields').disabled=Boolean(session.saving || session.stale || busy)
    el('close').disabled=Boolean(session.saving)
    el('save').textContent=id?'Move sampler':'Add sampler'
    el('save').disabled=(!id && points().length>=maxPoints) || !el('form').checkValidity()
    el('delete').disabled=!id
    el('clear').disabled=points().length===0
    el('clear').textContent=session.confirmClear?'Confirm clear all':'Clear all'
  }

  function rows(report) {
    el('rows').replaceChildren(...points().map((point,index)=>{
      const li=document.createElement('li'), color=document.createElement('span')
      const read=report?.samplers.find(item=>item.id===point.id)
      const text=document.createElement('span')
      color.className='photo-sampler-swatch'
      color.setAttribute('aria-hidden','true')
      if (read?.rgba) color.style.backgroundColor=`rgba(${read.rgba.slice(0,3).join(',')},${read.rgba[3]/255})`
      text.textContent=`${index+1}. ${point.id} · pixel ${point.pixel.join(', ')} · `+
        (read?.rgba ? `RGBA ${read.rgba.join(', ')} · ${read.sampled_pixels} sampled`
          : !inside(point)?'Outside canvas':'Readout pending')
      li.append(color,text)
      return li
    }))
  }

  function render(selected='') {
    const [w,h]=canvas()
    el('bounds').textContent=`0 ≤ X < ${w}, 0 ≤ Y < ${h} pixels`
    el('choice').replaceChildren(new Option('New sampler',''),...points().map((point,index)=>new Option(`${index+1}. ${point.id}`,point.id)))
    el('choice').value=points().some(point=>point.id===selected)?selected:''
    position()
    rows()
  }

  function position() {
    const point=points().find(p=>p.id===el('choice').value)
    el('x').value=point?.pixel[0] ?? ''
    el('y').value=point?.pixel[1] ?? ''
    session.confirmClear=false
    map()
    syncFields()
  }

  async function read() {
    const target=session
    if (!target || target.stale || target.saving) return
    target.controller?.abort()
    const controller=new AbortController(), revision=doc.revision, size=el('size').value
    target.controller=controller
    rows()
    el('status').textContent='Reading native composite…'
    try {
      const report=await request(`${target.root}/photo-sampler-points?revision=${revision}&size=${size}`,{signal:controller.signal})
      if (!guard(target) || target.controller!==controller || doc.revision!==revision || report.revision!==revision) return
      rows(report)
      el('status').textContent=report.samplers.length ? `Sampled current revision ${revision}.` : 'No saved sampler points.'
    } catch (error) {
      if (guard(target) && target.controller===controller && !controller.signal.aborted) {
        el('status').textContent=`Readout unavailable. ${error.message}`
      }
    }
  }

  function sync() {
    if (!el('open')) return
    el('open').hidden=!active()
    if (!session) return
    if (!guard(session)) {
      el('dialog').close()
      return
    }
    if (!session.saving && session.revision!==doc.revision) {
      session.controller?.abort()
      session.stale=true
      rows()
      el('status').textContent='The project changed. Reopen Color samplers to use the current revision.'
    }
    syncFields()
  }

  async function save(action) {
    const target=session
    if (!target || !guard(target) || target.saving || target.stale || busy || target.revision!==doc.revision) return
    let id=el('choice').value
    if (action==='set') {
      if (!el('form').reportValidity() || (!id && points().length>=maxPoints)) return
      action=id?'move':'add'
      if (!id) {
        let n=1
        while (points().some(point=>point.id==='sampler-'+n)) n++
        id='sampler-'+n
      }
    }
    if (action==='clear' && !target.confirmClear) {
      target.confirmClear=true
      el('status').textContent='Confirm to remove every sampler point in one edit.'
      syncFields()
      return
    }
    const edit={action}
    if (action!=='clear') edit.id=id
    if (action==='add' || action==='move') {
      edit.x=el('x').valueAsNumber
      edit.y=el('y').valueAsNumber
    }
    target.controller?.abort()
    target.saving=true
    el('status').textContent='Saving sampler points…'
    syncFields()
    let saved
    try {
      saved=await apply([{op:'photo_sampler_point',edit}],target.revision,message=>{
        if (guard(target)) el('status').textContent=message
      })
    } finally {
      target.saving=false
      if (guard(target)) {
        if (saved) {
          target.revision=doc.revision
          render(id)
          draw()
          read()
        }
        sync()
      }
    }
  }

  function bind() {
    el('open').addEventListener('click',()=>{
      if (!active() || el('dialog').open) return
      session={root:projectPrefix,revision:doc.revision}
      el('size').value='1'
      el('pins').checked=pinnedRoot===projectPrefix
      render(points()[0]?.id)
      const menu=$('#project-menu')
      if (menu.matches(':popover-open')) menu.hidePopover()
      el('dialog').showModal()
      el('choice').focus()
      read()
    })
    el('form').addEventListener('submit',event=>{event.preventDefault();save('set')})
    el('close').addEventListener('click',()=>el('dialog').close())
    el('dialog').addEventListener('cancel',event=>{if (session?.saving) event.preventDefault()})
    el('dialog').addEventListener('close',()=>{
      session?.controller?.abort()
      session=null
      if (active() && !focusControl(el('open'))) focusControl($('[popovertarget="project-menu"]'))
    })
    el('size').addEventListener('change',read)
    el('choice').addEventListener('change',position)
    el('delete').addEventListener('click',()=>save('delete'))
    el('clear').addEventListener('click',()=>save('clear'))
    el('pins').addEventListener('change',()=>{
      pinnedRoot=el('pins').checked?projectPrefix:null
      draw()
    })
    for (const axis of ['x','y']) {
      el(axis).addEventListener('input',()=>{
        session.confirmClear=false
        map()
        syncFields()
      })
    }
    el('map').addEventListener('click',event=>{
      if (!session || el('fields').disabled || !event.currentTarget.getScreenCTM()) return
      const point=new DOMPoint(event.clientX,event.clientY).matrixTransform(event.currentTarget.getScreenCTM().inverse())
      const area=dimensionsInMap()
      if (point.x<area.x || point.y<area.y || point.x>=area.x+area.w || point.y>=area.y+area.h) return
      el('x').value=Math.floor((point.x-area.x)/area.scale)
      el('y').value=Math.floor((point.y-area.y)/area.scale)
      session.confirmClear=false
      map()
      syncFields()
    })
  }

  return {markup,bind,sync,draw}
})()
