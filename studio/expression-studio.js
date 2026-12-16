/* global $, mode, doc, busy, playback, videoFrame, projectPrefix, apply, request, reloadState, escape, focusControl, stopVideo */
const ExpressionStudio = (() => {
  const el=id=>$('#expression-'+id)
  let session, timer
  const enabled=()=>mode==='video' && Boolean(doc?.timeline)
  const endpoint=()=>projectPrefix+'/render-queue'
  const stale=()=>session?.revision!==doc.revision
  const report=message=>el('error').textContent=message||''
  const submit=payload=>request(endpoint(),{
    method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(payload),
  })

  function sync() {
    if (el('open')) el('open').hidden=!enabled()
    if (!session || !el('dialog').open) return
    if (!enabled() || session.project!==projectPrefix) {el('dialog').close();return}
    el('review').hidden=!stale()
    el('status').textContent=stale()?`Project is at revision ${doc.revision}. Review before updating a formula or capturing a render.`:
      `Project revision ${session.revision}`
    el('controls').disabled=stale()||busy||session.editing
    el('enqueue').disabled=stale()||session.enqueuing
  }

  function readFields(keepDraft=false) {
    const layer=el('layer').value
    const property=el('property').value
    const saved=doc.expressions?.[layer]
    if (!keepDraft) {
      el('formula').value=saved?.bindings?.[property]?.source||''
      el('radius').value=saved?.blur ?? ''
    }
    el('remove-formula').disabled=!saved?.bindings?.[property]
    el('remove-blur').disabled=saved?.blur==null
    el('save-formula').disabled=!layer
    el('save-blur').disabled=!layer
  }

  function layerChoices(review=false) {
    const prior=review?el('layer').value:(el('layer').value||doc.selection)
    const grouped=new Set((doc.groups||[]).flatMap(group=>group.members))
    const layers=doc.layers.filter(layer=>!grouped.has(layer.id)&&!layer.locked&&!layer.track_locked)
    el('layer').innerHTML=layers.map(layer=>`<option value="${escape(layer.id)}" ${prior===layer.id?'selected':''}>${escape(layer.name||layer.id)}</option>`).join('')
    if (review && !layers.some(layer=>layer.id===prior)) {
      const missing=new Option('Choose an editable layer', '', true, true)
      missing.disabled=true
      el('layer').prepend(missing)
      el('layer').value=''
      report('The previous layer is unavailable. Copy your draft before selecting another layer.')
    }
  }

  async function updateJobs() {
    const current=session
    if (!current) return
    try {
      const {jobs}=await request(endpoint())
      if (session!==current) return
      const focused=document.activeElement?.closest('[data-render-action]')
      const focus=focused && [focused.dataset.job,focused.dataset.renderAction]
      const rows=jobs.map(job=>{
        const id=escape(job.id)
        const button=(action,label)=>`<button type="button" data-render-action="${action}" data-job="${id}">${label}</button>`
        const terminal=['done','failed','cancelled'].includes(job.status)
        const download=job.status==='done'?`<a href="${projectPrefix}/render-output/${id}" download>Download</a>`:''
        return `<li><div><strong>${job.spec.format.toUpperCase()} · revision ${job.revision}</strong>
          <span>${job.spec.format==='png'?'Frame '+job.spec.from:'Frames '+job.spec.from+'–'+job.spec.to} · ${escape(job.status)}</span>
          ${job.error?`<small>${escape(job.error)}</small>`:''}</div>
          <div class="expression-actions">
          ${job.status==='queued'?button('run','Run'):''}
          ${job.status==='running'||job.status==='queued'?button('cancel','Cancel'):''}
          ${['running','cancelling'].includes(job.status)?button('run','Check worker'):''}
          ${download}${terminal?button('remove','Remove job'):''}</div></li>`
      }).join('')
      if (rows!==current.rows) {
        current.rows=rows
        el('jobs').innerHTML=rows||'<li>No render jobs.</li>'
        if (focus) focusControl([...el('jobs').querySelectorAll('[data-render-action]')]
          .find(button=>button.dataset.job===focus[0]&&button.dataset.renderAction===focus[1]))
      }
    } catch (error) {
      if (session===current) report(error.message)
    }
  }

  async function change(edit) {
    const current=session
    if (!current || stale() || current.editing || busy || !edit.layer) return
    current.editing=true
    stopVideo()
    report('')
    sync()
    try {
      if (await apply([{op:'edit_expression',edit}],current.revision,report) && session===current) {
        current.revision=doc.revision
        layerChoices()
        readFields()
      }
    } finally {current.editing=false;sync()}
  }

  function syncRenderRange() {
    const single=el('format').value==='png'
    el('to').disabled=single
    el('to').closest('label').hidden=single
    el('from').closest('label').firstChild.textContent=single?'Frame':'First frame'
  }

  function open() {
    if (!enabled() || busy || el('dialog').open) return
    stopVideo()
    session={revision:doc.revision,project:projectPrefix}
    report('')
    layerChoices()
    readFields()
    el('from').value=el('to').value=videoFrame
    el('from').max=el('to').max=doc.timeline.frames-1
    syncRenderRange()
    el('dialog').showModal()
    sync()
    void updateJobs()
    timer=setInterval(updateJobs,550)
  }

  function bind() {
    document.body.insertAdjacentHTML('beforeend',`<dialog id="expression-dialog" aria-labelledby="expression-title">
      <header><h2 id="expression-title">Expressions and renders</h2><button type="button" id="expression-close">Close</button></header>
      <p role="status" id="expression-status"></p>
      <button type="button" id="expression-review" hidden>Review latest</button>
      <p id="expression-error" role="alert"></p>
      <fieldset id="expression-controls">
        <legend>Picture properties</legend>
        <div class="expression-fields">
          <label>Picture layer<select id="expression-layer"></select></label>
          <label>Property<select id="expression-property">
            <option value="x">X position</option><option value="y">Y position</option>
            <option value="opacity">Opacity</option><option value="blur">Blur radius</option>
          </select></label>
        </div>
        <form id="expression-form">
          <label>Formula<input id="expression-formula" maxlength="240" required placeholder="value + 12*sin(time*pi)"></label>
          <small>Use frame, time in seconds, value, pi, arithmetic, sin, cos, abs, min, max, or clamp.</small>
          <div class="expression-actions"><button type="submit" id="expression-save-formula">Save formula</button>
          <button type="button" id="expression-remove-formula">Remove formula</button></div>
        </form>
        <form id="expression-blur-form">
          <label>Gaussian blur (px)<input id="expression-radius" type="number" min="0" max="32" step="any" required></label>
          <div class="expression-actions"><button type="submit" id="expression-save-blur">Set blur</button>
          <button type="button" id="expression-remove-blur">Remove blur</button></div>
        </form>
      </fieldset>
      <form id="expression-render-form">
        <fieldset><legend>Render queue</legend>
        <div class="expression-fields">
          <label>Format<select id="expression-format"><option value="png">PNG frame</option><option value="apng">Animated PNG</option></select></label>
          <label>First frame<input id="expression-from" type="number" min="0" required></label>
          <label>Last frame<input id="expression-to" type="number" min="0" required></label>
        </div>
        <button type="submit" id="expression-enqueue">Capture revision</button></fieldset>
      </form>
      <ul id="expression-jobs" aria-label="Render jobs"></ul>
    </dialog>`)
    el('format').addEventListener('change',syncRenderRange)
    el('open').addEventListener('click',open)
    el('close').addEventListener('click',()=>el('dialog').close())
    el('dialog').addEventListener('close',()=>{session=null;clearInterval(timer);focusControl(el('open'))})
    el('review').addEventListener('click',async()=>{
      const current=session
      try {
        await reloadState()
        if (!current || current!==session) return
        current.revision=doc.revision
        report('')
        layerChoices(true)
        readFields(true)
        el('from').max=el('to').max=doc.timeline.frames-1
        sync()
      } catch(error){if (current===session) report(error.message)}
    })
    el('layer').addEventListener('change',()=>readFields())
    el('property').addEventListener('change',()=>readFields())
    el('form').addEventListener('submit',event=>{
      event.preventDefault()
      void change({kind:'set',layer:el('layer').value,property:el('property').value,source:el('formula').value})
    })
    el('remove-formula').addEventListener('click',()=>change({kind:'remove',layer:el('layer').value,property:el('property').value}))
    el('blur-form').addEventListener('submit',event=>{
      event.preventDefault()
      void change({kind:'blur',layer:el('layer').value,radius:el('radius').valueAsNumber})
    })
    el('remove-blur').addEventListener('click',()=>change({kind:'blur',layer:el('layer').value,radius:null}))
    el('render-form').addEventListener('submit',async event=>{
      event.preventDefault()
      if (!session || stale() || session.enqueuing) return
      const current=session,format=el('format').value,from=el('from').valueAsNumber
      const to=format==='png'?from:el('to').valueAsNumber
      current.enqueuing=true
      report('')
      sync()
      try {await submit({action:'enqueue',revision:current.revision,spec:{format,from,to}});await updateJobs()}
      catch(error){report(error.message)}
      finally{current.enqueuing=false;sync()}
    })
    el('jobs').addEventListener('click',async event=>{
      const button=event.target.closest('[data-render-action]')
      if (!button || !session) return
      button.disabled=true
      report('')
      try {await submit({action:button.dataset.renderAction,id:button.dataset.job});await updateJobs()}
      catch(error){report(error.message)}
      finally{button.disabled=false}
    })
  }

  return {bind,sync}
})()
