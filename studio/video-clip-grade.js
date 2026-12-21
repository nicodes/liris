/* global $, doc, mode, videoFrame, busy, projectPrefix, apply, request, reloadState, focusControl */
const VideoClipGrade = (() => {
  const get = name => $('#video-clip-grade-' + name)
  const defaults = {exposure:0,contrast:0,saturation:100}
  const fields = Object.keys(defaults)
  const available = () => mode==='video' && Boolean(doc?.timeline)
  const layers = () => doc.layers.filter(layer=>layer.span && layer.raster && !layer.guide)
  const layer = () => layers().find(item=>item.id===get('clip').value)
  let session
  const markup = () => `
    <dialog id="video-clip-grade-dialog" aria-labelledby="video-clip-grade-title">
      <header class="line between"><h2 id="video-clip-grade-title">Clip grade</h2>
        <button type="button" id="video-clip-grade-close">Close</button></header>
      <label>Picture clip <select id="video-clip-grade-clip"></select></label>
      <form id="video-clip-grade-form">
        <fieldset id="video-clip-grade-fields">
          <legend>Static SDR grade</legend>
          <label>Exposure (stops)<input type="number" name="exposure" min="-4" max="4" step="any" required></label>
          <label>Contrast (%)<input type="number" name="contrast" min="-100" max="100" step="any" required></label>
          <label>Saturation (%)<input type="number" name="saturation" min="0" max="200" step="any" required></label>
          <label>Preview frame<input type="number" name="frame" min="0" step="1" required></label>
        </fieldset>
        <p id="video-clip-grade-status" role="status"></p>
        <div class="publication-actions">
          <button type="button" id="video-clip-grade-reset">Reset draft</button>
          <button type="button" id="video-clip-grade-preview">Preview grade</button>
          <button type="button" id="video-clip-grade-refresh" hidden>Review latest revision</button>
          <button type="submit" id="video-clip-grade-save">Save reviewed grade</button>
        </div>
      </form>
      <img id="video-clip-grade-image" alt="Native graded frame composite" hidden>
    </dialog>`

  function clear() {
    session.review = null
    get('image').hidden = true
    get('image').removeAttribute('src')
  }

  function sync() {
    const button=get('open')
    if (button) button.hidden = !available()
    const state=session
    if (!state) return
    if (!available() || state.prefix!==projectPrefix) {
      if (get('dialog').open) get('dialog').close()
      return
    }
    const stale=state.revision!==doc.revision
    if (stale && state.kind!=='apply') {
      clear()
      state.message='The timeline changed. Review the latest revision before saving a grade.'
    }
    const pending=Boolean(state.kind), current=layer()
    get('clip').disabled=pending
    get('fields').disabled=pending || stale || !current
    get('reset').disabled=pending || stale || !current
    get('preview').disabled=pending || stale || !current
    get('save').disabled=pending || stale || !state.review || busy
    get('close').disabled=state.kind==='apply'
    get('refresh').hidden=!stale
    get('refresh').disabled=pending
    get('status').textContent=state.message || ''
  }

  function load(selected, frame=videoFrame) {
    get('clip').replaceChildren(...layers().map(item=>new Option(item.name || item.id,item.id)))
    if (layers().some(item=>item.id===selected)) get('clip').value=selected
    resetToSaved(frame)
  }

  function resetToSaved(frame=videoFrame) {
    clear()
    const current=layer()
    if (!current) {
      session.message='Add a picture clip with an explicit timed cut.'
      sync()
      return
    }
    const form=get('form').elements
    const grade=current.clip_grade || defaults
    for (const key of fields) form[key].value=grade[key]
    form.frame.min=current.span.start
    form.frame.max=current.span.end-1
    form.frame.value=frame>=current.span.start && frame<current.span.end ? frame : current.span.start
    session.message=`Saved clip grade · Revision ${session.revision}`
    sync()
  }

  async function review() {
    const state=session
    if (!state || state.kind || state.revision!==doc.revision || !get('form').reportValidity()) return
    const current=layer()
    if (!current) return
    const form=get('form').elements
    const grade={id:current.id,...Object.fromEntries(fields.map(key=>[key,form[key].valueAsNumber]))}
    const frame=form.frame.valueAsNumber
    clear()
    const controller=new AbortController()
    state.controller=controller
    state.kind='preview'
    state.message='Rendering native grade preview…'
    sync()
    try {
      const result=await request(state.prefix+'/preview-clip-grade',{method:'POST',
        headers:{'Content-Type':'application/json'},signal:controller.signal,
        body:JSON.stringify({revision:state.revision,edit:grade,frame})})
      if (state!==session || result.revision!==doc.revision || controller.signal.aborted) return
      state.review=grade
      state.message=`Grade ready · Frame ${frame} · Revision ${result.revision}`
      get('image').src='data:image/png;base64,'+result.png
      get('image').hidden=false
    } catch(error) {
      if (state===session && !controller.signal.aborted) state.message=error.message
    } finally {
      state.kind=null
      sync()
    }
  }

  function mount() {
    get('open').addEventListener('click',()=>{
      if (!available() || busy) return
      session={prefix:projectPrefix,revision:doc.revision}
      load(doc.selection)
      get('dialog').showModal()
      sync()
    })
    get('close').addEventListener('click',()=>get('dialog').close())
    get('dialog').addEventListener('cancel',event=>{if (session?.kind==='apply') event.preventDefault()})
    get('dialog').addEventListener('close',()=>{
      session?.controller?.abort()
      session=null
      focusControl(get('open'))
    })
    get('clip').addEventListener('change',()=>resetToSaved())
    get('fields').addEventListener('input',()=>{
      clear()
      session.message='Preview the changed grade before saving.'
      sync()
    })
    get('reset').addEventListener('click',()=>{
      for (const key of fields) get('form').elements[key].value=defaults[key]
      clear()
      session.message='Neutral grade draft. Preview before saving.'
      sync()
    })
    get('preview').addEventListener('click',review)
    get('form').addEventListener('submit',async event=>{
      event.preventDefault()
      const state=session
      if (!state?.review || state.kind || state.revision!==doc.revision || busy) return
      const frame=get('form').elements.frame.valueAsNumber
      state.kind='apply'
      state.message='Saving the reviewed grade…'
      sync()
      try {
        const saved=await apply([{op:'set_clip_grade',...state.review}],state.revision,message=>{
          if (session===state) state.message=message
        })
        if (session!==state) return
        if (saved) {
          state.revision=doc.revision
          resetToSaved(frame)
          state.message=`Grade saved · Revision ${doc.revision}`
        } else {
          clear()
          await reloadState().catch(()=>{})
        }
      } finally {
        state.kind=null
        sync()
      }
    })
    get('refresh').addEventListener('click',async()=>{
      const state=session, selected=get('clip').value
      try {
        await reloadState()
        if (session!==state) return
        state.revision=doc.revision
        load(selected,get('form').elements.frame.valueAsNumber)
      } catch(error) {
        if (session===state) state.message=error.message
      }
      sync()
    })
  }
  return {markup,mount,sync}
})()
