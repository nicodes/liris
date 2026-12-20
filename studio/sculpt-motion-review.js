/* global $, doc, focusControl, jsonReply, mode, projectPrefix, saveDownload, sculptDraft, sculptView, SculptAnimationStudio, SculptLightingStudio */
const SculptMotionReviewStudio = (() => {
  const el = id => $('#sculpt-motion-review-' + id)
  let revision, prefix, controller, cached

  function markup() {
    return `<dialog id="sculpt-motion-review-dialog" aria-labelledby="sculpt-motion-review-title">
      <header class="between"><h2 id="sculpt-motion-review-title">Motion review</h2>
        <form method="dialog"><button type="submit">Close</button></form>
      </header>
      <form id="sculpt-motion-review-form">
        <div class="sculpt-review-fields">
          <label>Saved camera<select name="camera" required autofocus></select></label>
          <label>View<select name="view"><option value="material">Material</option><option value="shaded">Shaded</option><option value="wire">Wireframe</option></select></label>
          <label>First frame<input type="number" name="from" min="0" step="1" value="0" required></label>
          <label>Last frame<input type="number" name="to" min="0" step="1" required></label>
          <label>Samples<input type="number" name="samples" min="1" max="16" step="1" value="6" required></label>
          <label>Sheet columns<input type="number" name="columns" min="1" max="8" step="1" value="3" required></label>
          <label>Cell width (px)<input type="number" name="width" min="1" max="512" step="1" value="192" required></label>
          <label>Cell height (px)<input type="number" name="height" min="1" max="512" step="1" value="144" required></label>
        </div>
        <div class="cluster">
          <button type="submit" class="cta">Render review</button>
          <button type="button" id="sculpt-motion-review-png" disabled>Download PNG</button>
          <button type="button" id="sculpt-motion-review-json" disabled>Download JSON</button>
        </div>
      </form>
      <p id="sculpt-motion-review-status" role="status"></p>
      <ol id="sculpt-motion-review-cells" aria-label="Sampled frames"></ol>
    </dialog>`
  }

  function enabled() {
    return mode==='sculpt' && Boolean(doc?.timeline?.frames && doc?.sculpt_cameras?.length)
      && Boolean(shownMesh())
  }

  function shownMesh() {
    return doc?.sculpt || doc?.sculpt_scene?.objects?.length
  }

  function clear(message='') {
    controller?.abort()
    controller=null
    if (cached) URL.revokeObjectURL(cached.url)
    cached=null
    el('cells').replaceChildren()
    el('png').disabled=el('json').disabled=true
    el('status').textContent=message
  }

  function configure() {
    const fields=el('form').elements
    const value=fields.camera.value
    const cameras=doc.sculpt_cameras.map(camera=>new Option(camera.name,camera.name))
    fields.camera.replaceChildren(...cameras)
    if (cameras.some(camera=>camera.value===value)) fields.camera.value=value
    const last=doc.timeline.frames-1
    fields.from.max=fields.to.max=last
    fields.from.value=Math.min(fields.from.valueAsNumber||0,last)
    fields.to.value=Math.min(Number.isNaN(fields.to.valueAsNumber)?last:fields.to.valueAsNumber,last)
  }

  function sync() {
    const open=el('open')
    if (!open) return
    open.disabled=!enabled()
    open.title=open.disabled?'Save a camera and timeline to review motion.':'Review saved timeline frames'
    if (!el('dialog').open) return
    if (!enabled() || prefix!==projectPrefix) {
      el('dialog').close()
    } else if (revision!==doc.revision) {
      clear('The project changed. Render a new review at the current revision.')
      revision=doc.revision
      configure()
    }
  }

  function open() {
    if (!enabled() || el('dialog').open) return
    const panel=$('#sculpt-motion-tools')
    if (panel?.matches(':popover-open')) panel.hidePopover()
    if (prefix!==projectPrefix) el('form').reset()
    clear(sculptDraft?'Apply or discard the mesh transform before reviewing frames.':'')
    revision=doc.revision
    prefix=projectPrefix
    configure()
    el('dialog').showModal()
  }

  function show(report,blob) {
    cached={report,blob,url:URL.createObjectURL(blob)}
    const [width,height]=report.sheet_size
    const entries=report.cells.map(cell=>{
      const [x,y,w,h]=cell.pixel_box
      const tile=document.createElement('span')
      tile.className='sculpt-review-thumbnail'
      tile.style.aspectRatio=w+'/'+h
      tile.style.backgroundImage='url('+cached.url+')'
      tile.style.backgroundSize=(100*width/w)+'% '+(100*height/h)+'%'
      tile.style.backgroundPosition=(width===w ? 0 : 100*x/(width-w))+'% '+(height===h ? 0 : 100*y/(height-h))+'%'
      const button=document.createElement('button')
      button.type='button'
      button.dataset.reviewFrame=cell.frame
      const title=document.createElement('strong')
      title.textContent='Frame '+cell.frame
      const seconds=document.createElement('span')
      const time=cell.timestamp
      seconds.textContent=(time.numerator/time.denominator).toFixed(3)+' s'
      const state=document.createElement('small')
      state.textContent=cell.blank?'Blank':cell.edge_touches.length?'Touches '+cell.edge_touches.join(', ')+' edge':''
      button.append(tile,title,seconds)
      if (state.textContent) button.append(state)
      const row=document.createElement('li')
      row.append(button)
      return row
    })
    el('cells').replaceChildren(...entries)
    el('png').disabled=el('json').disabled=false
    const blank=report.cells.filter(cell=>cell.blank).length
    const touch=report.cells.filter(cell=>cell.edge_touches.length).length
    el('status').textContent=`${entries.length} sampled frames · ${blank} blank · ${touch} touching an edge`
  }

  async function render(event) {
    event.preventDefault()
    if (!enabled() || !el('dialog').open || prefix!==projectPrefix || revision!==doc.revision) return
    if (sculptDraft) {clear('Apply or discard the mesh transform before reviewing frames.');return}
    clear('Rendering the saved frames…')
    const active=new AbortController()
    controller=active
    const expected=revision, project=prefix
    const query=new URLSearchParams(new FormData(event.currentTarget))
    query.set('revision',expected)
    try {
      const response=await fetch(project+'/sculpt-motion-sheet?'+query,{signal:active.signal})
      const {report,png}=await jsonReply(response)
      if (controller!==active || !el('dialog').open || project!==projectPrefix || expected!==doc.revision) return
      if (report.revision!==expected) throw Error('The preview belongs to another revision.')
      const bytes=Uint8Array.from(atob(png),character=>character.charCodeAt(0))
      show(report,new Blob([bytes],{type:'image/png'}))
    } catch (error) {
      if (controller===active) el('status').textContent=error.message
    } finally {
      if (controller===active) controller=null
    }
  }

  function setup() {
    el('open').addEventListener('click',open)
    el('form').addEventListener('input',()=>clear())
    el('form').addEventListener('submit',render)
    el('dialog').addEventListener('close',()=>{
      clear()
      focusControl(document.querySelector('[popovertarget="sculpt-motion-tools"]'))
    })
    el('png').addEventListener('click',()=>{if(cached) saveDownload(cached.blob,'motion-sheet.png')})
    el('json').addEventListener('click',()=>{
      if(cached) saveDownload(new Blob([JSON.stringify(cached.report,null,2)],{type:'application/json'}),'motion-sheet.json')
    })
    el('cells').addEventListener('click',event=>{
      const button=event.target.closest('[data-review-frame]')
      if (!button || !cached || cached.report.revision!==doc.revision || prefix!==projectPrefix) return
      if (sculptDraft) {el('status').textContent='Apply or discard the mesh transform before reviewing frames.';return}
      const {camera,view}=cached.report.options
      sculptView=view
      if (view==='material') SculptLightingStudio.clearPreview()
      SculptAnimationStudio.reviewFrame(Number(button.dataset.reviewFrame),camera)
      el('dialog').close()
    })
  }

  return {markup,setup,sync}
})()
